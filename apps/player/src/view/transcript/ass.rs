use super::*;
use crate::ffmpeg::AssScript;
use std::io::{self, BufWriter, Write};

impl PlayerView {
    pub(in crate::view) fn save_ass(&mut self, script: Arc<AssScript>, timing: Timing) {
        self.export_file(
            "Save synchronized ASS subtitles as a new file",
            "-synced",
            "Advanced SubStation Alpha",
            "ass",
            Box::new(move |path| {
                capture::write_subtitle(path, "ass", |out| {
                    write_script(BufWriter::new(out), &script, timing)
                })
            }),
        );
    }
}

fn timestamp(cs: u128) -> String {
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

fn write_script(mut out: impl Write, script: &AssScript, timing: Timing) -> io::Result<()> {
    out.write_all(script.header.as_bytes())?;
    writeln!(out, "[Events]")?;
    writeln!(
        out,
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text"
    )?;
    let mut written = false;
    let centiseconds = |time| (timing.media(time).as_micros() + 5000) / 10000;
    for event in &script.events {
        let start = centiseconds(event.start);
        let end = centiseconds(event.end);
        if end <= start {
            continue;
        }
        writeln!(
            out,
            "Dialogue: {},{},{},{}",
            event.layer,
            timestamp(start),
            timestamp(end),
            event.fields
        )?;
        written = true;
    }
    if !written {
        return Err(io::Error::other(
            "No subtitles remain after timing adjustment",
        ));
    }
    out.flush()
}

#[test]
#[ignore = "tools/test-ass.sh supplies matching external and embedded ASS tracks"]
fn styled_subtitles_synchronized_ass_roundtrip() {
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_ASS").unwrap());
    let ms = Duration::from_millis;
    let timing = Timing::fit(
        Mark {
            cue: ms(1000),
            media: ms(700),
        },
        Mark {
            cue: ms(6000),
            media: ms(6700),
        },
    )
    .unwrap();
    for (name, stream) in [("styled.ass", -1), ("embedded.mkv", 1)] {
        let input = CString::new(root.join(name).as_os_str().as_encoded_bytes()).unwrap();
        let index =
            Captions::index_source(Source::local(&input), stream, None, &AtomicBool::new(false))
                .unwrap();
        let mut view = PlayerView::default();
        view.path = Some(root.join("movie.mkv"));
        view.apply(Action::SaveAss(Arc::new(index.script.unwrap()), timing));
        let request = view.take_effect().unwrap();
        let EffectPayload::DialogSave(dialog) = &request.payload else {
            panic!()
        };
        assert_eq!(dialog.default_name.as_deref(), Some("movie-synced.ass"));
        let output = root.join(format!("{name}-synced.ass"));
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(Some(vec![output.display().to_string()])),
        });
        drop(view);
        let text = std::fs::read_to_string(&output).unwrap();
        assert_eq!(text.matches("[Events]").count(), 1);
        assert!(text.contains("Style: Default,DejaVu Sans,34"));
        assert!(
            text.contains(
                r"Dialogue: 2,0:00:06.70,0:00:10.30,Default,,0,0,0,,{\move(80,180,560,180)"
            )
        );
        let file = CString::new(output.as_os_str().as_encoded_bytes()).unwrap();
        let cues = Captions::index(&file, -1, None, &Default::default()).unwrap();
        assert_eq!(
            cues.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
            [
                (ms(0), ms(6700)),
                (ms(700), ms(5500)),
                (ms(6700), ms(10300))
            ]
        );
        let mut reader =
            Captions::open(Source::local(&file), -1, None, Duration::ZERO, None).unwrap();
        for (time, right) in [(7300, false), (9700, true)] {
            reader.at(ms(time)).unwrap();
            let layer = reader
                .styled
                .as_mut()
                .unwrap()
                .render(ms(time), [640, 360], Default::default())
                .unwrap();
            let red = layer
                .runs
                .iter()
                .find(|run| {
                    run.bitmap
                        .pixels()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[..3] == [255, 0, 0] && p[3] >= 200)
                })
                .unwrap();
            assert_eq!(red.offset[0] > 320, right);
        }
    }
}

#[test]
fn styled_export_uses_all_secondary_events_when_search_is_empty() {
    struct Panel(Transcript, Option<Action>);
    impl TreeView for Panel {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            let mut state = Snapshot {
                seekable: true,
                ..Default::default()
            };
            state.primary.track = Some(0);
            state.secondary.track = Some(1);
            state.secondary.timing = Timing::default().adjusted(Some(-1250));
            if let Some(action) = self.0.panel(ui, &state, 272.) {
                self.1 = Some(action);
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.ass");
    let script = r"[Script Info]
ScriptType: v4.00+
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,25,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,12,12,22,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Gone
Dialogue: 1,0:00:01.00,0:00:02.00,Default,Name,0,0,0,,{\i1}Hello, world!\N你好
Dialogue: 2,0:00:02.00,0:00:03.00,Default,,0,0,0,,Second
";
    std::fs::write(&path, script).unwrap();
    let path = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let index =
        Captions::index_source(Source::local(&path), -1, None, &AtomicBool::new(false)).unwrap();
    let mut panel = Transcript::default();
    panel.select(Lane::Secondary);
    let lane = &mut panel.indices[1];
    lane.scan = Scan::Ready;
    lane.cues = Arc::new(index.cues);
    lane.script = index.script.map(Arc::new);
    lane.query = "no match".into();
    lane.filter();
    assert!(lane.matches.is_empty());
    let mut app = plico_tree::TreeTester::new(Panel(panel, None));
    app.click("Export styled ASS…");
    let Some(Action::SaveAss(script, timing)) = app.view_mut().1.take() else {
        panic!()
    };
    drop(app);
    let mut output = Vec::new();
    write_script(&mut output, &script, timing).unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(!text.contains("Gone"));
    assert!(text.contains(
        r"Dialogue: 1,0:00:00.00,0:00:00.75,Default,Name,0,0,0,,{\i1}Hello, world!\N你好"
    ));
    assert!(text.contains("Second"));
    assert!(write_script(Vec::new(), &script, Timing::default().adjusted(Some(-4000))).is_err());
}
