//! PLS stores queue order in numbered File keys. Titles and durations are
//! advisory, so use the same media metadata as a directly opened file.
use super::{Batch, MAX_ENTRIES, Path, resolve_entry};
use std::collections::BTreeMap;

pub(super) fn read(contents: &str, base: &Path, batch: &mut Batch) -> Result<(), String> {
    let mut lines = contents
        .lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with([';', '#']));
    if !lines
        .next()
        .is_some_and(|(_, line)| line.eq_ignore_ascii_case("[playlist]"))
    {
        return Err("Missing [playlist] header".into());
    }
    let mut entries = BTreeMap::new();
    let mut count = None;
    for (number, line) in lines {
        let invalid = || format!("Invalid PLS entry on line {number}");
        let (key, value) = line.split_once('=').ok_or_else(invalid)?;
        let key = key.trim();
        let value = value.trim();
        if key.eq_ignore_ascii_case("NumberOfEntries") {
            if count.is_some() {
                return Err(invalid());
            }
            count = Some(value.parse::<usize>().map_err(|_| invalid())?);
        } else if key
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("File"))
        {
            let index = key[4..].parse::<usize>().map_err(|_| invalid())?;
            if !(1..=MAX_ENTRIES).contains(&index)
                || value.is_empty()
                || entries.insert(index, (number, value)).is_some()
            {
                return Err(invalid());
            }
        } else if key.starts_with('[') {
            return Err(invalid());
        }
    }
    if entries.is_empty() {
        return Err("The playlist is empty".into());
    }
    if count.is_some_and(|n| n != entries.len())
        || entries.last_key_value().unwrap().0 != &entries.len()
    {
        return Err("PLS file numbering or entry count is inconsistent".into());
    }
    if entries.len() + batch.files.len() > MAX_ENTRIES {
        return Err("Too many playlist entries".into());
    }
    for (number, value) in entries.into_values() {
        batch.files.push(resolve_entry(base, value, number)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{expand, needs_expansion};
    use std::fs;

    #[test]
    fn numbered_files_keep_duplicates_and_signed_urls() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("radio.PLS");
        let local = dir.path().join("音 楽.flac");
        fs::write(&local, []).unwrap();
        let url = "https://radio.example/live?k=a=b";
        fs::write(&list, format!("\u{feff}; comment\r\n[Playlist]\r\nFile3=音 楽.flac\nTitle1=Test\nfile2 = {url}\nLength1=-1\nFile1=音 楽.flac\nNumberOfEntries=3\nVersion=2")).unwrap();
        assert!(needs_expansion(&list));
        assert_eq!(
            expand(vec![list]).unwrap().files,
            [local.clone(), url.into(), local]
        );
    }

    #[test]
    fn reject_inconsistent_or_unsafe_lists() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("broken.pls");
        for entry in [
            "File0=https://example.org",
            "File1=https://example.org\nFILE1=https://other.example",
            "File2=https://example.org",
            "File1=https://example.org\nNumberOfEntries=2",
            "File1=https://example.org\nFile2=https://user:secret@example.org",
            "File1=broken.pls",
            "File1=//server/audio.mp3",
            "File1=ftp://example.org",
        ] {
            fs::write(&list, format!("[playlist]\n{entry}")).unwrap();
            assert!(expand(vec![list.clone()]).is_err(), "{entry}");
        }
        fs::write(&list, "File1=https://example.org").unwrap();
        assert!(expand(vec![list]).is_err());
    }
}
