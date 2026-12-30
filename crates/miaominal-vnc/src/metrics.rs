//! Opt-in local timings. The upstream RFB decoder has already produced the
//! event. Application time includes JPEG decoding, not upstream decompression.
use std::time::{Duration, Instant};

pub(crate) struct Metrics {
    start: Instant,
    first: bool,
    frames: u32,
    apply: Duration,
    copy: Duration,
}

impl Metrics {
    pub(crate) fn configured() -> Option<Self> {
        (std::env::var_os("MIAOMINAL_VNC_METRICS").as_deref() == Some("1".as_ref())).then(|| Self {
            start: Instant::now(),
            first: true,
            frames: 0,
            apply: Duration::ZERO,
            copy: Duration::ZERO,
        })
    }

    pub(crate) fn applied(&mut self, elapsed: Duration) {
        self.apply += elapsed;
    }

    pub(crate) fn copied(&mut self, elapsed: Duration) {
        self.copy += elapsed;
        self.frames += 1;
        let interval = self.start.elapsed();
        if self.first {
            eprintln!(
                "VNC first CPU snapshot after RFB initialization {interval:?}, apply {:?}, copy {:?}",
                self.apply, self.copy
            );
            self.first = false;
        } else if interval >= Duration::from_secs(5) {
            eprintln!(
                "VNC {:.1} snapshots/s, mean rectangle processing {:?}/snapshot, mean CPU copy {:?}",
                f64::from(self.frames) / interval.as_secs_f64(),
                self.apply / self.frames,
                self.copy / self.frames,
            );
        } else {
            return;
        }
        self.frames = 0;
        self.apply = Duration::ZERO;
        self.copy = Duration::ZERO;
        self.start = Instant::now();
    }
}
