//! One playback worker owns all network readers for a session. FFmpeg polls
//! its interrupt callback while blocked. Report only long waits, without a
//! timer thread or a UI wake for every packet.
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};

const STALL: Duration = Duration::from_millis(90);
const SHOW_AFTER: Duration = Duration::from_millis(400);

pub(crate) struct StreamIo {
    cancelled: AtomicBool,
    epoch: Instant,
    start_us: AtomicU64,
    buffering: AtomicBool,
    stalled_us: AtomicU64,
    notify: Box<dyn Fn(bool) + Send + Sync>,
}

impl StreamIo {
    pub(crate) fn new(notify: impl Fn(bool) + Send + Sync + 'static) -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            epoch: Instant::now(),
            start_us: AtomicU64::new(u64::MAX),
            buffering: AtomicBool::new(false),
            stalled_us: AtomicU64::new(0),
            notify: Box::new(notify),
        }
    }

    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(super) fn interrupt(&self) -> bool {
        if self.cancelled.load(Ordering::Relaxed) {
            return true;
        }
        let start = self.start_us.load(Ordering::Relaxed);
        if self
            .epoch
            .elapsed()
            .saturating_sub(Duration::from_micros(start))
            >= SHOW_AFTER
            && !self.buffering.swap(true, Ordering::Relaxed)
        {
            // Never unwind a host callback through FFmpeg's C stack.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.notify)(true)))
                .is_err()
            {
                self.cancel();
                return true;
            }
        }
        false
    }

    pub(super) fn begin(&self) -> Operation<'_> {
        self.start_us
            .store(self.epoch.elapsed().as_micros() as u64, Ordering::Relaxed);
        Operation(self)
    }

    pub(crate) fn take_stall(&self) -> Duration {
        Duration::from_micros(self.stalled_us.swap(0, Ordering::Relaxed))
    }
}

pub(super) struct Operation<'a>(&'a StreamIo);
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        let io = self.0;
        let start = io.start_us.swap(u64::MAX, Ordering::Relaxed);
        let elapsed = (io.epoch.elapsed().as_micros() as u64).saturating_sub(start);
        if Duration::from_micros(elapsed) >= STALL {
            io.stalled_us.fetch_add(elapsed, Ordering::Relaxed);
        }
        if io.buffering.swap(false, Ordering::Relaxed) {
            (io.notify)(false);
        }
    }
}
