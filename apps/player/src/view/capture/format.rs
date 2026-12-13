use plico::Bitmap;
use std::{
    io::{BufWriter, Write},
    path::Path,
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::view) enum Format {
    #[default]
    Png,
    Jpeg,
    Webp,
}

impl Format {
    pub const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Png, "PNG"),
        (Self::Jpeg, "JPEG · 92%"),
        (Self::Webp, "WebP · lossless"),
    ];

    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    pub(super) fn save(self, image: &Bitmap, path: &Path) -> Result<()> {
        let folder = path.parent().ok_or("Invalid destination")?;
        if let Some(extension) = path.extension() {
            let format = match extension.to_str().map(str::to_ascii_lowercase).as_deref() {
                Some("png") => Self::Png,
                Some("jpeg" | "jpg") => Self::Jpeg,
                Some("webp") => Self::Webp,
                _ => return Err("Choose a .png, .jpg, .jpeg or .webp file".into()),
            };
            format.encode(image, folder)?.persist(path)?;
        } else {
            // The dialog could not have confirmed overwriting the suffixed name.
            self.encode(image, folder)?
                .persist_noclobber(path.with_extension(self.extension()))?;
        }
        Ok(())
    }

    pub(super) fn quick_save(self, image: &Bitmap, dir: &Path, stem: &str) -> Result<String> {
        let mut file = self.encode(image, dir)?;
        let ext = self.extension();
        for index in 1..=9999 {
            let name = if index == 1 {
                format!("{stem}.{ext}")
            } else {
                format!("{stem}-{index}.{ext}")
            };
            match file.persist_noclobber(dir.join(&name)) {
                Ok(_) => return Ok(name),
                Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => file = e.file,
                Err(e) => return Err(e.into()),
            }
        }
        Err("Too many screenshots at this position".into())
    }

    fn encode(self, image: &Bitmap, dir: &Path) -> Result<NamedTempFile> {
        use image::codecs::{jpeg::JpegEncoder, webp::WebPEncoder};
        let [width, height] = image.dimensions();
        let mut file = NamedTempFile::new_in(dir)?;
        let mut out = BufWriter::new(file.as_file_mut());
        match self {
            Self::Png => {
                let mut encoder = png::Encoder::new(&mut out, width, height);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder.write_header()?;
                writer.write_image_data(image.pixels())?;
                writer.finish()?;
            }
            Self::Jpeg => {
                // Feed the encoder borrowed opaque RGBA blocks instead of
                // allocating a second full-resolution RGB buffer.
                let rgba = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
                    width,
                    height,
                    image.pixels(),
                )
                .ok_or("Invalid screenshot dimensions")?;
                JpegEncoder::new_with_quality(&mut out, 92).encode_image(&rgba)?;
            }
            Self::Webp => {
                WebPEncoder::new_lossless(&mut out).encode(
                    image.pixels(),
                    width,
                    height,
                    image::ExtendedColorType::Rgba8,
                )?;
            }
        }
        out.flush()?;
        drop(out);
        Ok(file)
    }
}
