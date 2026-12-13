//! One-shot window sizes. The host owns scale and the final size, including
//! window-manager constraints. Resizing by hand never triggers another fit.
use super::*;
use plico_desktop::{
    ExtensionContext, ShellExtension, WakeCallback, WindowResourceKey, initial_window_resource_key,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) enum SizeMode {
    Fit,
    Half,
    Actual,
    Double,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum OnOpen {
    #[default]
    Keep,
    Fit,
    Actual,
    Fullscreen,
}

impl OnOpen {
    pub const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Keep, "Keep window size"),
        (Self::Fit, "Fit to picture"),
        (Self::Actual, "Actual pixels"),
        (Self::Fullscreen, "Enter fullscreen"),
    ];
}

#[derive(Clone, Copy)]
pub(super) struct PictureArea {
    video: [u32; 2],
    stage: [f64; 2],
    chrome: [f64; 2],
    min_stage_width: f64,
}

impl PictureArea {
    pub(super) fn measure(video: [u32; 2], viewport: [f32; 2], stage: [f64; 2]) -> Option<Self> {
        if video.contains(&0) || stage.iter().any(|v| !v.is_finite() || *v <= 0.) {
            return None;
        }
        let chrome = std::array::from_fn(|i| (f64::from(viewport[i]) - stage[i]).max(0.));
        Some(Self {
            video,
            stage,
            chrome,
            min_stage_width: 0.,
        })
    }

    fn size(self, mode: SizeMode, scale: f64, display: Option<[u32; 2]>) -> [u32; 2] {
        let [w, h] = self.video.map(f64::from);
        let ratio = match mode {
            SizeMode::Fit => (self.stage[0] / w).min(self.stage[1] / h),
            SizeMode::Half => 0.5 / scale,
            SizeMode::Actual => 1. / scale,
            SizeMode::Double => 2. / scale,
        };
        // The display mode includes desktop panels and window decorations.
        // Reserve some space for them and shrink both axes by the same factor.
        let ratio = match (mode, display) {
            (SizeMode::Fit, _) | (_, None) => ratio,
            (_, Some([dw, dh])) => {
                let available =
                    |pixels: u32, chrome: f64| (f64::from(pixels) * 0.90 / scale - chrome).max(1.);
                ratio
                    .min(available(dw, self.chrome[0]) / w)
                    .min(available(dh, self.chrome[1]) / h)
            }
        };
        let target = [(w * ratio).max(self.min_stage_width), h * ratio];
        std::array::from_fn(|i| (self.chrome[i] + target[i]).round().max(1.) as u32)
    }
}

#[derive(Default, Clone)]
pub(crate) struct WindowSizing(Rc<Requests>);

#[derive(Default)]
struct Requests {
    main: Cell<Option<(PictureArea, SizeMode)>>,
    mini: Cell<Option<(WindowResourceKey, [u32; 2])>>,
}

impl ShellExtension for WindowSizing {
    fn initialize(&mut self, _: WakeCallback) -> Result<(), String> {
        Ok(())
    }

    fn poll(&mut self, context: &mut ExtensionContext<'_>) {
        if let Some((key, video)) = self.0.mini.take()
            && let Some(metrics) = context.window_metrics(key)
            && !metrics.fullscreen
            && !metrics.maximized
        {
            let edge = metrics.logical_width.max(metrics.logical_height);
            let limit = context
                .window_monitor_size(key)
                .map(|size| size.map(|px| f64::from(px) * 0.9 / metrics.scale_factor));
            let [width, height] = mini_size(video, edge, limit);
            context.resize_window(key, width, height);
        }
        let Some((area, mode)) = self.0.main.take() else {
            return;
        };
        let key = initial_window_resource_key(0);
        if let Some(metrics) = context.window_metrics(key)
            && !metrics.fullscreen
            && !metrics.maximized
            && metrics.scale_factor.is_finite()
            && metrics.scale_factor > 0.
        {
            let [w, h] = area.size(mode, metrics.scale_factor, context.window_monitor_size(key));
            context.resize_window(key, w, h);
        }
    }
}

impl WindowSizing {
    pub(super) fn refit_mini(&self, key: WindowResourceKey, video: [u32; 2]) {
        self.0.mini.set(Some((key, video)));
    }
}

// Keep the user's long edge when switching between portrait and landscape.
// Very narrow or panoramic movies can still require bars at the window minimum.
pub(super) fn mini_size(video: [u32; 2], edge: u32, limit: Option<[f64; 2]>) -> [u32; 2] {
    let [w, h] = video.map(|n| f64::from(n.max(1)));
    let mut scale = (f64::from(edge) / w.max(h)).max(240. / w).max(135. / h);
    // Avoid growing a tiny cropped strip to a window thousands of pixels tall.
    scale = scale.min(f64::from(edge.max(480)) / w.max(h));
    if let Some([mw, mh]) = limit {
        scale = scale.min(mw / w).min(mh / h);
    }
    [
        ((w * scale).round() as u32).max(240),
        ((h * scale).round() as u32).max(135),
    ]
}

impl PlayerView {
    pub(crate) fn sizing_extension(&self) -> Box<dyn ShellExtension> {
        Box::new(self.sizing.clone())
    }

    pub(super) fn request_size(&self, mut area: PictureArea, mode: SizeMode) {
        if !self.fullscreen && !self.pip.active() {
            // Do not cross the sidebar breakpoint and hide the movie
            // when sizing down a portrait or low-resolution video.
            if self.panel.is_some() {
                area.min_stage_width = f64::from(sidebar::MIN_STAGE);
            }
            self.sizing.0.main.set(Some((area, mode)));
            if let Some(wake) = &self.wake {
                wake();
            }
        }
    }
}

#[test]
fn fit_preserves_video_extent_and_native_size_accounts_for_dpi_and_controls() {
    let area = PictureArea::measure([1920, 1080], [1280., 820.], [960., 640.]).unwrap();
    assert_eq!(area.size(SizeMode::Fit, 1.25, None), [1280, 720]);
    assert_eq!(area.size(SizeMode::Actual, 2., None), [1280, 720]);
    assert_eq!(area.size(SizeMode::Half, 1.5, None), [960, 540]);
    assert_eq!(area.size(SizeMode::Double, 2., None), [2240, 1260]);
    let portrait = PictureArea::measure([1080, 1920], [960., 640.], [960., 640.]).unwrap();
    assert_eq!(portrait.size(SizeMode::Fit, 1., None), [360, 640]);
    assert_eq!(
        portrait.size(SizeMode::Double, 1., Some([1920, 1080])),
        [547, 972]
    );
    assert_eq!(
        area.size(SizeMode::Double, 2., Some([3200, 2000])),
        [1440, 810]
    );
    let panel = PictureArea {
        min_stage_width: 400.,
        ..area
    };
    assert_eq!(panel.size(SizeMode::Half, 3., None), [720, 360]);
    assert!(PictureArea::measure([0, 1], [960., 640.], [960., 640.]).is_none());
}

#[test]
fn mini_retains_long_edge_and_respects_portrait_screen_limit() {
    assert_eq!(mini_size([720, 1280], 640, None), [360, 640]);
    assert_eq!(mini_size([1280, 720], 640, None), [640, 360]);
    assert_eq!(
        mini_size([1080, 1920], 1600, Some([1200., 800.])),
        [450, 800]
    );
    assert_eq!(mini_size([1, 4096], 480, None), [240, 480]);
}

#[test]
#[ignore = "tools/test-video.sh"]
fn video_tools_opening_size_measures_paused_picture_once() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let mut view = PlayerView::default();
    view.settings.on_open = OnOpen::Fit;
    view.open(file, Some((Duration::ZERO, false)));
    crate::view::tests::wait(&mut view, &mut |s| {
        s.frame.is_some() && s.state == State::Paused
    });
    let mut app = plico_tree::TreeTester::with_viewport(view, plico_tree::Size::new(960., 620.));
    app.frame();
    app.advance(Duration::from_millis(17));
    let (area, mode) = app.view().sizing.0.main.take().expect("initial resize");
    assert_eq!(mode, SizeMode::Fit);
    assert_eq!(area.size(mode, 1., None), [960, 540]);
    app.source.request_rebuild();
    app.advance(Duration::from_millis(17));
    assert!(app.view().sizing.0.main.get().is_none());
}
