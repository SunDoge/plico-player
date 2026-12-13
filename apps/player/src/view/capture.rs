use super::*;
use plico::Bitmap;
use plico_platform::effect::{ClipboardContent, ClipboardImage, DialogFilter, SaveDialogRequest};
use std::{path::Path, sync::mpsc, thread::JoinHandle};

mod composite;
mod format;
pub(super) use format::Format;
pub(super) const FOLDER_KEY: &str = "screenshot-folder-v1";

pub(super) enum Destination {
    Dialog,
    Quick,
    Clipboard,
}

struct Frame {
    image: Bitmap,
    subtitles: [Option<composite::Caption>; 2],
}

type Save = Box<dyn FnOnce(&Path) -> Result<(), String> + Send>;
enum Output {
    Saved,
    Clipboard(ClipboardImage),
    Quick(String),
    Retry(Bitmap, String, Format),
}
type Export = Result<Output, String>;
type SaveTask = (JoinHandle<()>, mpsc::Receiver<Export>);

#[derive(Default)]
pub(super) struct Capture {
    pub folder: Option<PathBuf>,
    pub message: Option<String>,
    dialog: Option<(EffectId, Save)>,
    saving: std::collections::VecDeque<SaveTask>,
    clipboard: Option<EffectId>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        for (handle, _) in self.saving.drain(..) {
            let _ = handle.join();
        }
    }
}

impl PlayerView {
    pub(super) fn set_screenshot_folder(&mut self, folder: Option<PathBuf>) {
        if let Some(store) = &self.key_store {
            let result = match &folder {
                Some(dir) => store.set(FOLDER_KEY, dir),
                None => store.delete(FOLDER_KEY),
            };
            if let Err(error) = result {
                self.load_error = Some(error.to_string());
                return;
            }
        }
        self.capture.folder = folder;
    }

    fn export_busy(&self) -> bool {
        self.capture.clipboard.is_some()
            || self.capture.dialog.is_some()
            || !self.capture.saving.is_empty()
            || self.chooser.is_some()
    }

    pub(super) fn export_file(
        &mut self,
        title: &str,
        suffix: &str,
        format: &str,
        extension: &str,
        save: Save,
    ) {
        if self.export_busy() {
            return;
        }
        let name = format!("{}{suffix}.{extension}", self.file_stem());
        self.save_dialog(
            title,
            name,
            DialogFilter {
                name: format.into(),
                extensions: vec![extension.into()],
            },
            save,
        );
    }

    fn file_stem(&self) -> String {
        self.path
            .as_deref()
            .map(crate::media::display)
            .and_then(Path::file_stem)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    fn frame_dialog(&mut self, title: &str, stem: String, format: Format, frame: Frame) {
        let mut extensions = ["png", "jpg", "jpeg", "webp"];
        // Some native dialogs use the first filter extension for bare names.
        extensions.sort_by_key(|ext| *ext != format.extension());
        self.save_dialog(
            title,
            format!("{stem}.{}", format.extension()),
            DialogFilter {
                name: "Screenshot".into(),
                extensions: extensions.map(String::from).into(),
            },
            Box::new(move |path| {
                format
                    .save(&frame.render()?, path)
                    .map_err(|e| e.to_string())
            }),
        );
    }

    fn save_dialog(&mut self, title: &str, name: String, filter: DialogFilter, save: Save) {
        let id = self
            .effects
            .push(EffectPayload::DialogSave(SaveDialogRequest {
                title: Some(title.into()),
                default_name: Some(name),
                filters: vec![filter],
                ..Default::default()
            }));
        self.capture.dialog = Some((id, save));
    }

    pub(super) fn save_original(&mut self, file: std::sync::Arc<tempfile::TempPath>) {
        let Some(index) = crate::ffmpeg::subtitle_format(&file) else {
            return;
        };
        let ext = crate::ffmpeg::SUBTITLE_EXTENSIONS[index];
        // Hold the exact track alive even if playback advances during the dialog.
        self.export_file(
            "Save original subtitles as a new file",
            "",
            &ext.to_ascii_uppercase(),
            ext,
            Box::new(move |path| {
                write_subtitle(path, ext, |out| {
                    let mut input = std::fs::File::open(&*file)?;
                    std::io::copy(&mut input, out)?;
                    Ok(())
                })
            }),
        );
    }

    pub(super) fn save_subtitles(&mut self, track: transcript::Srt) {
        self.export_file(
            "Save synchronized subtitles as a new file",
            "-synced",
            "SubRip",
            "srt",
            Box::new(move |path| track.save(path)),
        );
    }

    pub(super) fn capture_frame(&mut self, include_subtitles: bool, destination: Destination) {
        // A short burst can encode in parallel. Bound memory for high resolution
        // frames and never stack native dialogs or clipboard requests.
        let quick = matches!(destination, Destination::Quick) && self.capture.folder.is_some();
        if self.capture.dialog.is_some()
            || self.capture.clipboard.is_some()
            || self.chooser.is_some()
            || self.capture.saving.len() >= if quick { 3 } else { 1 }
        {
            self.capture.message = Some("Export in progress".into());
            self.refresh = true;
            return;
        }
        let Some(state) = self.visible_snapshot() else {
            return;
        };
        let subtitles = if include_subtitles {
            let styles = self.settings.caption_style;
            [
                composite::Caption::snapshot(
                    &state.primary,
                    styles.for_lane(Lane::Primary),
                    Lane::Primary,
                ),
                composite::Caption::snapshot(
                    &state.secondary,
                    styles.for_lane(Lane::Secondary),
                    Lane::Secondary,
                ),
            ]
        } else {
            [None, None]
        };
        let image = match state.frame {
            Some(Picture::Bitmap(bitmap)) => bitmap,
            #[cfg(target_os = "linux")]
            Some(Picture::External(frame)) => {
                let Some(gpu) = self.gpu.as_ref() else { return };
                match crate::gpu::capture(gpu, &frame) {
                    Ok(image) => image,
                    Err(error) => {
                        self.load_error = Some(error);
                        return;
                    }
                }
            }
            None => return,
        };
        let suffix = if subtitles.iter().any(Option::is_some) {
            "-subtitles"
        } else {
            ""
        };
        let frame = Frame { image, subtitles };
        if matches!(destination, Destination::Clipboard) {
            self.start_export(Box::new(move || {
                let image = frame.render()?;
                let [width, height] = image.dimensions();
                Ok(Output::Clipboard(ClipboardImage {
                    width,
                    height,
                    rgba: image
                        .try_into_rgba()
                        .unwrap_or_else(|shared| shared.pixels().to_vec()),
                }))
            }));
            return;
        }
        let suffix = format!("-{}ms{suffix}", state.position.as_millis());
        let format = self.settings.screenshot_format;
        if matches!(destination, Destination::Quick)
            && let Some(folder) = self.capture.folder.clone()
        {
            let name = quick_name(&self.file_stem(), &suffix);
            self.start_export(Box::new(move || {
                let image = frame.render()?;
                match format.quick_save(&image, &folder, &name) {
                    Ok(file) => Ok(Output::Quick(file)),
                    Err(_) => Ok(Output::Retry(image, name, format)),
                }
            }));
            return;
        }
        self.frame_dialog(
            "Save video frame",
            format!("{}{suffix}", self.file_stem()),
            format,
            frame,
        );
    }

    fn start_export(&mut self, job: Box<dyn FnOnce() -> Export + Send>) {
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.clone();
        self.load_error = None;
        let task = std::thread::spawn(move || {
            let _ = tx.send(job());
            if let Some(wake) = wake {
                wake();
            }
        });
        self.capture.saving.push_back((task, rx));
    }

    pub(super) fn complete_capture(&mut self, completion: &EffectCompletion) -> bool {
        if self.capture.clipboard == Some(completion.id) {
            self.capture.clipboard = None;
            if !matches!(completion.result, EffectResult::Unit) {
                self.load_error = Some("Could not copy the frame to the clipboard".into());
            }
            self.refresh = true;
            return true;
        }
        if self
            .capture
            .dialog
            .as_ref()
            .is_none_or(|(id, _)| *id != completion.id)
        {
            return false;
        }
        let (_, save) = self.capture.dialog.take().unwrap();
        self.refresh = true;
        match &completion.result {
            EffectResult::DialogPaths(Some(paths)) if !paths.is_empty() => {
                let path = PathBuf::from(&paths[0]);
                self.start_export(Box::new(move || save(&path).map(|_| Output::Saved)));
            }
            EffectResult::Error { message, .. } => self.load_error = Some(message.clone()),
            _ => {}
        }
        true
    }

    pub(super) fn poll_capture(&mut self) {
        while self.capture.dialog.is_none()
            && self.capture.clipboard.is_none()
            && let Some((_, rx)) = self.capture.saving.front()
        {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Ok(Output::Saved)) => {}
                Ok(Ok(Output::Quick(file))) => {
                    self.capture.message = Some(format!("Saved · {file}"))
                }
                Ok(Ok(Output::Retry(image, name, format))) => {
                    self.frame_dialog(
                        "Screenshot folder unavailable — save frame as",
                        name,
                        format,
                        Frame {
                            image,
                            subtitles: [None, None],
                        },
                    );
                }
                Ok(Ok(Output::Clipboard(image))) => {
                    self.capture.clipboard = Some(self.effects.push(
                        EffectPayload::ClipboardWriteContent(ClipboardContent {
                            image: Some(image),
                            ..Default::default()
                        }),
                    ));
                }
                Ok(Err(error)) => self.load_error = Some(error),
                Err(_) => self.load_error = Some("File export stopped".into()),
            }
            self.capture.saving.pop_front();
            self.refresh = true;
        }
    }
}

impl Frame {
    fn render(self) -> Result<Bitmap, String> {
        composite::Caption::composite(self.subtitles, self.image)
    }
}

fn quick_name(stem: &str, suffix: &str) -> String {
    // Leave room for a timestamp and collision counter even with four-byte UTF-8.
    let mut name: String = stem
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':'))
        .take(48)
        .collect();
    if name.trim_start_matches('.').trim().is_empty() {
        name = "Frame".into();
    }
    format!("{}{suffix}", name.trim_start_matches('.'))
}

pub(super) fn write_subtitle(
    path: &Path,
    extension: &str,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    let path = if path.extension().is_none() {
        path.with_extension(extension)
    } else if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
    {
        path.to_owned()
    } else {
        return Err(format!("Choose a new .{extension} file"));
    };
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("Invalid destination")?)
        .map_err(|e| e.to_string())?;
    write(file.as_file_mut()).map_err(|e| e.to_string())?;
    file.persist_noclobber(path)
        .map_err(|e| format!("Could not save subtitles to a new file: {}", e.error))?;
    Ok(())
}

#[test]
fn png_preserves_frame_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frame.png");
    let image = Bitmap::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
    Format::Png.save(&image, &path).unwrap();
    let file = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels).unwrap();
    assert_eq!([frame.width, frame.height], image.dimensions());
    assert_eq!(&pixels[..frame.buffer_size()], image.pixels());
}

#[cfg(test)]
mod tests;
