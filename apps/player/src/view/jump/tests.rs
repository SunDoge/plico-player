use super::*;
use plico_tree::TreeTester;

fn dialog() -> Dialog {
    let snapshot = Snapshot {
        seekable: true,
        duration: Some(Duration::from_secs(90)),
        state: State::Paused,
        ..Default::default()
    };
    Dialog::new(&snapshot, Duration::from_millis(12_500)).unwrap()
}

#[test]
fn timecodes_and_offsets_are_checked_before_seeking() {
    assert_eq!(
        parse_time("2:01:03.075"),
        Ok(Duration::from_millis(7_263_075))
    );
    assert_eq!(parse_time("65:00"), Ok(Duration::from_secs(3900)));
    for (input, ms) in [
        ("0", 0),
        (" 1:30 ", 90_000),
        ("+0:10.5", 23_000),
        ("-12.50", 0),
        ("1.007", 1007),
        ("0%", 0),
        ("100%", 90_000),
        ("37.5%", 33_750),
        ("+5%", 17_000),
        ("-10%", 3_500),
    ] {
        let d = Dialog {
            input: input.into(),
            ..dialog()
        };
        assert_eq!(d.target(), Ok(Target::Point(Duration::from_millis(ms))));
    }
    for input in [
        "",
        "-",
        "++2",
        "100.001%",
        "+90%",
        "-20%",
        "1:20%",
        "%%",
        "1.1234%",
        "-12.501",
        "+78",
        "91",
        "1:60",
        "0:60:10",
        "1::2",
        "1.2.3",
        "NaN",
        "12.1234",
        "18446744073709551615:00",
    ] {
        let d = Dialog {
            input: input.into(),
            ..dialog()
        };
        assert!(d.target().is_err(), "{input}");
    }
}

#[test]
fn percentage_input_previews_time_and_does_not_activate_shortcuts() {
    let mut app = TreeTester::new(PlayerView::default());
    app.view_mut().jump = Some(dialog());
    app.source.request_rebuild();
    app.frame();
    app.type_text("37.5%");
    assert!(app.has_text("Go to 0:33.750"));
    app.press_key("Enter");
    assert_eq!(app.view().notice.as_ref().unwrap().1, "0:33.750");
}

#[test]
fn jump_window_handles_keyboard_focus_cancel_and_reopen() {
    let mut app = TreeTester::new(PlayerView::default());
    app.view_mut().jump = Some(dialog());
    app.source.request_rebuild();
    app.frame();
    app.type_text("95");
    assert_eq!(app.view().jump.as_ref().unwrap().input, "95");
    app.press_key("Enter");
    assert!(app.has_text("Outside the duration of this file"));
    assert!(app.view().jump.is_some());
    app.press_key("Escape");
    assert!(app.view().jump.is_none());
    assert!(app.view().notice.is_none());
    app.advance(Duration::from_millis(400));
    app.view_mut().jump = Some(dialog());
    app.source.request_rebuild();
    app.frame();
    app.type_text("-2.25");
    assert!(app.has_text("Go to 0:10.250"));
    app.press_key("Enter");
    assert!(app.view().jump.is_none());
    assert_eq!(app.view().notice.as_ref().unwrap().1, "0:10.250");
}

#[test]
fn checked_ranges_use_start_for_end_offsets() {
    let ms = Duration::from_millis;
    let mut d = dialog();
    for (input, a, b) in [
        ("0:01.500 .. +0.750", 1500, 2250),
        ("00:00:01,250 --> 00:00:02,000", 1250, 2000),
        ("-1 .. +5", 11500, 16500),
        ("50%..100%", 45000, 90000),
    ] {
        d.input = input.into();
        assert_eq!(d.target(), Ok(Target::Range(ms(a), ms(b))));
    }
    d.edit_loop(Loop::Range(ms(10), ms(20)));
    assert_eq!(d.input, "0:00.010 .. 0:00.020");
    for input in [
        "1", "..2", "1..", "10..9", "0..0", "89..+2", "1..2..3", "1..NaN",
    ] {
        d.input = input.into();
        assert!(d.target().is_err(), "{input}");
    }
}

#[test]
fn paste_subtitle_range_and_confirm() {
    let mut app = TreeTester::new(PlayerView::default());
    app.view_mut().jump = Some(dialog());
    app.source.request_rebuild();
    app.frame();
    app.type_text("00:00:02,000 --> 00:00:04,250");
    assert!(app.has_text("Loop 0:02.000 – 0:04.250"));
    app.click("Set loop");
    assert!(app.view().jump.is_none());
    assert_eq!(
        app.view().notice.as_ref().unwrap().1,
        "Loop 0:02.000 – 0:04.250"
    );
}

#[test]
#[ignore = "tools/test-video.sh supplies a seekable clip"]
fn playlist_exact_loop_and_copy_time() {
    use crate::view::tests::wait;
    let mut view = PlayerView::default();
    let at = Duration::from_millis(1234);
    view.open(
        PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap()),
        Some((at, false)),
    );
    wait(&mut view, &mut |s| {
        s.position == at && s.frame.is_some() && s.state == State::Paused
    });
    assert!(view.run_shortcut(shortcuts::Command::CopyTime, Duration::ZERO));
    let req = view.take_effect().unwrap();
    assert!(matches!(&req.payload,EffectPayload::ClipboardWrite{text} if text=="0:01.234"));
    assert!(view.run_shortcut(shortcuts::Command::EditLoop, Duration::ZERO));
    let mut app = TreeTester::new(view);
    app.frame();
    app.type_text("+2.125");
    assert!(
        app.has_text("Loop 0:01.234 – 0:03.359"),
        "{}",
        app.view().jump.as_ref().unwrap().input
    );
    app.press_key("Enter");
    let range = Loop::Range(at, Duration::from_millis(3359));
    wait(app.view_mut(), &mut |s| {
        s.state == State::Paused && s.position == at && s.region == range
    });
    app.advance(Duration::from_millis(400));
    assert!(app.view_mut().apply(Action::EditLoop));
    app.source.request_rebuild();
    app.frame();
    assert_eq!(
        app.view().jump.as_ref().unwrap().input,
        "0:01.234 .. 0:03.359"
    );
    app.press_key("Escape");
    assert!(app.view().jump.is_none());
    assert_eq!(
        app.view().playback.as_ref().unwrap().snapshot().region,
        range
    );
}
