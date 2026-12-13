use super::*;
use plico::Bitmap;
use plico_platform::effect::{DialogFilter, SaveDialogRequest};
use std::{path::Path, sync::mpsc, thread::JoinHandle};

mod composite;

struct Frame {
    image: Bitmap,
    subtitles: [Option<composite::Caption>; 2],
}

type Save = Box<dyn FnOnce(&Path) -> Result<(), String> + Send>;
type SaveTask = (JoinHandle<()>, mpsc::Receiver<Result<(), String>>);

#[derive(Default)]
pub(super) struct Capture {
    dialog: Option<(EffectId, Save)>,
    saving: Option<SaveTask>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some((handle, _)) = self.saving.take() {
            let _ = handle.join();
        }
    }
}

impl PlayerView {
    fn export_busy(&self) -> bool {
        self.capture.dialog.is_some() || self.capture.saving.is_some() || self.chooser.is_some()
    }

    fn export_file(
        &mut self,
        title: &str,
        suffix: &str,
        format: &str,
        extension: &str,
        save: Save,
    ) {
        let stem = self
            .path
            .as_deref()
            .map(crate::media::display)
            .and_then(Path::file_stem)
            .unwrap_or_default()
            .to_string_lossy();
        let id = self
            .effects
            .push(EffectPayload::DialogSave(SaveDialogRequest {
                title: Some(title.into()),
                default_name: Some(format!("{stem}-{suffix}.{extension}")),
                filters: vec![DialogFilter {
                    name: format.into(),
                    extensions: vec![extension.into()],
                }],
                ..Default::default()
            }));
        self.capture.dialog = Some((id, save));
    }

    pub(super) fn save_subtitles(&mut self, track: transcript::Srt) {
        if !self.export_busy() {
            self.export_file(
                "Save synchronized subtitles as a new file",
                "synced",
                "SubRip",
                "srt",
                Box::new(move |path| track.save(path)),
            );
        }
    }

    pub(super) fn capture_frame(&mut self, include_subtitles: bool) {
        if self.export_busy() {
            return;
        }
        let Some(state) = self.visible_snapshot() else {
            return;
        };
        let subtitles = if include_subtitles {
            let style = self.settings.caption_style;
            [
                composite::Caption::snapshot(&state.primary, style, Lane::Primary),
                composite::Caption::snapshot(&state.secondary, style, Lane::Secondary),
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
        self.export_file(
            "Save video frame",
            &format!("{}ms{suffix}", state.position.as_millis()),
            "PNG",
            "png",
            Box::new(move |path| frame.save(path)),
        );
    }

    pub(super) fn complete_capture(&mut self, completion: &EffectCompletion) -> bool {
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
                let (tx, rx) = mpsc::channel();
                let wake = self.wake.clone();
                self.load_error = None;
                let task = std::thread::spawn(move || {
                    let _ = tx.send(save(&path));
                    if let Some(wake) = wake {
                        wake();
                    }
                });
                self.capture.saving = Some((task, rx));
            }
            EffectResult::Error { message, .. } => self.load_error = Some(message.clone()),
            _ => {}
        }
        true
    }

    pub(super) fn poll_capture(&mut self) {
        let Some((_, rx)) = &self.capture.saving else {
            return;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Ok(())) => {}
            Ok(Err(error)) => self.load_error = Some(error),
            Err(_) => self.load_error = Some("File export stopped".into()),
        }
        self.capture.saving = None;
        self.refresh = true;
    }
}

impl Frame {
    fn save(self, path: &Path) -> Result<(), String> {
        let image = composite::Caption::composite(self.subtitles, self.image)?;
        save(&image, path).map_err(|e| e.to_string())
    }
}

fn save(image: &Bitmap, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let [width, height] = image.dimensions();
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("Invalid destination")?)?;
    let mut encoder = png::Encoder::new(file.as_file_mut(), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(image.pixels())?;
    writer.finish()?;
    file.persist(path)?;
    Ok(())
}

#[test]
fn png_preserves_frame_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frame.png");
    let image = Bitmap::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
    save(&image, &path).unwrap();
    let file = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels).unwrap();
    assert_eq!([frame.width, frame.height], image.dimensions());
    assert_eq!(&pixels[..frame.buffer_size()], image.pixels());
}

#[cfg(test)]
mod tests;
