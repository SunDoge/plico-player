use super::*;
use crate::subtitles::Backdrop;

/// Reuse the font resolver and glyph cache across cues on one subtitle track.
pub(crate) struct Plain {
    renderer: Renderer,
    size: [u32; 2],
    backdrop: Backdrop,
    ink: crate::subtitles::Ink,
    family: crate::subtitles::Family,
    bold: bool,
}

impl Plain {
    pub fn sample(
        slot: &mut Option<Self>,
        text: &str,
        same_text: bool,
        size: [u32; 2],
        style: Style,
    ) -> Result<Arc<Layer>, String> {
        let rebuild = slot
            .as_ref()
            .is_none_or(|c| c.size != size || c.backdrop != style.backdrop);
        if rebuild {
            let height = (1000. * f64::from(size[1]) / f64::from(size[0].max(1)))
                .round()
                .max(1.);
            let (border, outline, alpha) = match style.backdrop {
                Backdrop::Box => (3, 4, "00"),
                Backdrop::Dim => (3, 4, "68"),
                Backdrop::Outline => (1, 2, "00"),
                Backdrop::Heavy => (1, 4, "00"),
                Backdrop::None => (1, 0, "00"),
            };
            let header = format!(
                "[Script Info]\nScriptType: v4.00+\nPlayResX: 1000\nPlayResY: {height}\nScaledBorderAndShadow: yes\n\
                [V4+ Styles]\n\
                Style: Default,sans-serif,32,&H00FFFFFF,&H000000FF,&H{alpha}101010,&H80000000,-1,0,0,0,100,100,0,0,{border},{outline},0,2,20,20,18,1\n"
            );
            *slot = Some(Self {
                renderer: Renderer::new(header.as_bytes(), std::iter::empty())?,
                size,
                backdrop: style.backdrop,
                ink: style.ink,
                family: style.family,
                bold: style.bold,
            });
        }
        let this = slot.as_mut().unwrap();
        if rebuild
            || !same_text
            || this.ink != style.ink
            || this.family != style.family
            || this.bold != style.bold
        {
            let [_, r, g, b] = style.ink.rgb().to_be_bytes();
            let font = style.family.name().unwrap_or("sans-serif");
            let bold = u8::from(style.bold);
            let mut event =
                format!(r"0,0,Default,,0,0,0,,{{\1c&H{b:02X}{g:02X}{r:02X}&\b{bold}\fn{font}}}");
            // Keep plain text literal even when it contains ASS override sequences.
            for ch in text.chars() {
                match ch {
                    '\n' => event.push_str(r"\N"),
                    '\r' => (),
                    '{' => event.push_str(r"\{"),
                    '}' => event.push_str(r"\}"),
                    '\\' => event.push_str("\\\u{200b}"),
                    _ => event.push(ch),
                }
            }
            let cue = std::ffi::CString::new(event).map_err(|e| e.to_string())?;
            this.renderer.clear();
            this.renderer
                .push(&cue, Duration::ZERO, Duration::from_secs(1));
            this.ink = style.ink;
            this.family = style.family;
            this.bold = style.bold;
        } else if this.renderer.configuration == Some((size, style))
            && let Some(layer) = &this.renderer.layer
        {
            return Ok(layer.clone());
        }
        this.renderer.render(Duration::ZERO, size, style)
    }
}

#[test]
fn plain_cue_reuses_pixels_and_preserves_literal_tags() {
    let mut slot = None;
    let mut style = Style::default();
    let size = [640, 360];
    let text = r"{\1c&H0000FF&}Sample";
    let first = Plain::sample(&mut slot, text, false, size, style).unwrap();
    let again = Plain::sample(&mut slot, text, true, size, style).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    let pixels = |layer: &Layer, rgb: [u8; 3]| {
        layer
            .runs
            .iter()
            .flat_map(|run| run.bitmap.pixels().as_chunks::<4>().0)
            .filter(|px| px[..3] == rgb)
            .map(|px| u64::from(px[3]))
            .sum::<u64>()
    };
    assert_eq!(pixels(&first, [255, 0, 0]), 0);
    assert!(pixels(&first, [255; 3]) > 0);
    let mut coverage = Vec::new();
    for backdrop in [
        Backdrop::Box,
        Backdrop::Dim,
        Backdrop::Heavy,
        Backdrop::Outline,
        Backdrop::None,
    ] {
        style.backdrop = backdrop;
        let layer = Plain::sample(&mut slot, text, true, size, style).unwrap();
        coverage.push(pixels(&layer, [16; 3]));
    }
    assert!(coverage[0] > coverage[1] && coverage[1] > 0, "{coverage:?}");
    assert!(coverage[2] > coverage[3] && coverage[3] > 0, "{coverage:?}");
    assert_eq!(coverage[4], 0);
    let next = Plain::sample(&mut slot, "Next", false, size, style).unwrap();
    assert!(pixels(&next, [255; 3]) > 0);
    assert!(pixels(&next, [255; 3]) < pixels(&first, [255; 3]));
}
