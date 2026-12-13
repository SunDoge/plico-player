//! Playback worker startup diagnostics. No paths or stream URLs in logs.
//! The ordinary player builds this as a zero-sized no-op.
pub(crate) struct Startup {
    #[cfg(any(test, feature = "profiling"))]
    start: std::time::Instant,
    #[cfg(any(test, feature = "profiling"))]
    last: std::time::Instant,
}

impl Startup {
    pub fn new() -> Self {
        #[cfg(any(test, feature = "profiling"))]
        let start = std::time::Instant::now();
        Self {
            #[cfg(any(test, feature = "profiling"))]
            start,
            #[cfg(any(test, feature = "profiling"))]
            last: start,
        }
    }

    #[cfg(any(test, feature = "profiling"))]
    pub fn mark(&mut self, stage: &'static str) {
        let now = std::time::Instant::now();
        let elapsed = now.duration_since(self.last);
        self.last = now;
        if cfg!(feature = "profiling") || elapsed.as_millis() >= 100 {
            eprintln!(
                "Plico Player: startup worker={:?} stage={stage} us={} cumulative_us={}",
                std::thread::current().id(),
                elapsed.as_micros(),
                now.duration_since(self.start).as_micros()
            );
        }
    }

    #[cfg(not(any(test, feature = "profiling")))]
    pub fn mark(&mut self, _: &'static str) {}
}
