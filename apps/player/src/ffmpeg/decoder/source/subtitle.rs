//! Explicit, bounded network fetch. Never let a downloaded playlist open
//! nested files or streams. Validate the text track before changing playback.
use super::*;
use std::{
    ffi::CString,
    io::Write,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use tempfile::TempPath;

const LIMIT: usize = 4 * 1024 * 1024;
const FAILED: &str = "Subtitle download failed. Check the link and try again.";
const INVALID: &str = "No readable text subtitles found at this URL.";

struct Request<'a> {
    start: Instant,
    cancelled: &'a AtomicBool,
}

unsafe extern "C" fn stop(opaque: *mut c_void) -> i32 {
    // SAFETY: the request outlives both the open and the AVIO context.
    let request = unsafe { &*opaque.cast::<Request<'_>>() };
    (request.cancelled.load(Ordering::Relaxed)
        || request.start.elapsed() >= Duration::from_secs(20))
    .into()
}

struct Reader(*mut AVIOContext);
impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: the slot is null or uniquely owned by this reader.
        unsafe {
            avio_closep(&mut self.0);
        }
    }
}

pub(crate) fn download_subtitle(
    path: &Path,
    cancel: &AtomicBool,
) -> Result<TempPath, &'static str> {
    let uri = path.to_str().ok_or(FAILED)?;
    if crate::media::parse(uri).as_deref() != Ok(path) {
        return Err(FAILED);
    }
    let ext = crate::ffmpeg::subtitle_format(crate::media::display(path))
        .map(|i| crate::ffmpeg::SUBTITLE_EXTENSIONS[i])
        .filter(|ext| !matches!(*ext, "sup" | "idx"))
        .ok_or("Use an SRT, VTT, ASS, SSA or LRC link.")?;
    let url = CString::new(uri).map_err(|_| FAILED)?;
    let mut file = tempfile::Builder::new()
        .prefix("Online-")
        .suffix(&format!(".{ext}"))
        .tempfile()
        .map_err(|_| FAILED)?;
    let mut request = Request {
        start: Instant::now(),
        cancelled: cancel,
    };
    let interrupt = AVIOInterruptCB {
        callback: Some(stop),
        opaque: (&raw mut request).cast(),
    };
    let mut options = Options::default();
    let protocols = if uri.starts_with("https://") {
        c"https,tls,tcp,httpproxy"
    } else {
        c"http,https,tls,tcp,httpproxy"
    };
    for (key, value) in network_options().chain([(c"protocol_whitelist", protocols)]) {
        options.set(key, value).map_err(|_| FAILED)?;
    }
    let mut reader = Reader(null_mut());
    // SAFETY: strings and callback state live through close. FFmpeg consumes
    // recognized dictionary entries and Options drops the remainder.
    unsafe {
        check(avio_open2(
            &mut reader.0,
            url.as_ptr(),
            AVIO_FLAG_READ as i32,
            &interrupt,
            &mut options.0,
        ))
        .map_err(|_| FAILED)?;
    }
    let mut bytes = 0;
    let mut buffer = [0; 16384];
    loop {
        // SAFETY: successful open and an exclusive writable buffer.
        let count = unsafe { avio_read(reader.0, buffer.as_mut_ptr(), buffer.len() as i32) };
        if count == PLAYER_EOF {
            break;
        }
        if count <= 0 || cancel.load(Ordering::Relaxed) {
            return Err(FAILED);
        }
        bytes += count as usize;
        if bytes > LIMIT {
            return Err("Online subtitles must be at most 4 MiB.");
        }
        file.write_all(&buffer[..count as usize])
            .map_err(|_| FAILED)?;
    }
    drop(reader);
    let file = file.into_temp_path();
    let name = CString::new(file.as_os_str().as_encoded_bytes()).map_err(|_| FAILED)?;
    if Captions::index(&name, -1, None, cancel)
        .map_err(|_| INVALID)?
        .is_empty()
    {
        return Err(INVALID);
    }
    Ok(file)
}
