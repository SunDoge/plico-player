use super::{Comment, Mode, Track};
use std::io::{self, Write};

const WIDTH: f64 = 1280.;
const HEIGHT: f64 = 720.;
const HEADER: &str = r#"[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
WrapStyle: 2
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Danmaku,sans-serif,25,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,0,1,5,0,0,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"#;

fn timestamp(seconds: f64) -> String {
    let cs = (seconds * 100.).round() as u64;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

impl Track {
    pub(in crate::view) fn write_ass(
        &self,
        mut out: impl Write,
        delay: i32,
        opacity: u8,
    ) -> io::Result<()> {
        out.write_all(HEADER.as_bytes())?;
        let alpha = 255 - u16::from(opacity) * 255 / 100;
        let mut written = false;
        for comment in &self.items {
            let offset = f64::from(delay) / 1000.;
            let start = (comment.start + offset).max(0.);
            let end = comment.start + offset + comment.duration(comment.width());
            if end < 0.005 || end >= 360_000. {
                continue;
            }
            let [r, g, b] = comment.color;
            let edge = comment.edge();
            // Never interpret a comment as an override block or a line break.
            let text = comment
                .text
                .replace('{', "｛")
                .replace('}', "｝")
                .replace('\\', "＼");
            let motion = comment.motion(start - offset);
            writeln!(
                out,
                r"Dialogue: 0,{},{},Danmaku,,0,0,0,,{{{}\fs{}\1c&H{b:02X}{g:02X}{r:02X}&\4c&H{edge:02X}{edge:02X}{edge:02X}&\alpha&H{alpha:02X}&}}{}",
                timestamp(start),
                timestamp(end),
                motion,
                comment.size,
                text
            )?;
            written = true;
        }
        if !written {
            return Err(io::Error::other(
                "No comments remain in the ASS time range.",
            ));
        }
        out.flush()
    }
}

impl Comment {
    fn motion(&self, at: f64) -> String {
        let y = (HEIGHT * self.center_y()).round() as i32;
        let end = match self.mode {
            Mode::Top | Mode::Bottom => return format!(r"\an5\pos(640,{y})"),
            Mode::Scroll => -self.width(),
            Mode::Reverse => 1.,
        };
        // Negative delay can put the first frame halfway through a move.
        let start = self.x(at.max(self.start), self.width()).unwrap_or(end);
        format!(
            r"\an4\move({:.0},{y},{:.0},{y})",
            start * WIDTH,
            end * WIDTH
        )
    }
}
