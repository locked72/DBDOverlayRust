//! Lightweight optional performance telemetry (OFF by default, ~0 ns relaxed atomic gate when OFF).
//!
//! Activated when either:
//! - the existing user diagnostic switch (`cfg.diag_log_enabled`) is enabled, OR
//! - environment variable `DBD_PERF_DIAG=1` is set at startup.
//!
//! Records microsecond durations into fixed-capacity stack/ring buckets (zero heap allocations
//! on the hot path) and periodically flushes exact `p50`, `p95`, `p99`, and `max` summaries
//! through `DiagLog`'s existing async EcoQoS writer (`recognition_diag.log`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum PerfMetric {
    MainLoop = 0,
    Capture = 1,
    TabCapture = 2,
    Process = 3,
    Ocr = 4,
    Render = 5,
    GpuWait = 6,
    HudAcquire = 7,
    InputGap = 8,
    PreInput = 9,
    InputWork = 10,
    HudWork = 11,
    OverlayPush = 12,
    Present = 13,
}

impl PerfMetric {
    pub const COUNT: usize = 14;

    pub const ALL: [Self; Self::COUNT] = [
        Self::MainLoop,
        Self::Capture,
        Self::TabCapture,
        Self::Process,
        Self::Ocr,
        Self::Render,
        Self::GpuWait,
        Self::HudAcquire,
        Self::InputGap,
        Self::PreInput,
        Self::InputWork,
        Self::HudWork,
        Self::OverlayPush,
        Self::Present,
    ];

    pub const fn as_code(self) -> &'static str {
        match self {
            Self::MainLoop => "main_loop",
            Self::Capture => "capture",
            Self::TabCapture => "tab_capture",
            Self::Process => "process",
            Self::Ocr => "ocr",
            Self::Render => "render",
            Self::GpuWait => "gpu_wait",
            Self::HudAcquire => "hud_acquire",
            Self::InputGap => "input_gap",
            Self::PreInput => "pre_input",
            Self::InputWork => "input_work",
            Self::HudWork => "hud_work",
            Self::OverlayPush => "overlay_push",
            Self::Present => "present",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerfSummary {
    pub metric: PerfMetric,
    pub count: usize,
    pub p50_us: u32,
    pub p95_us: u32,
    pub p99_us: u32,
    pub max_us: u32,
}

const BUCKET_CAP: usize = 512;

struct RingBucket {
    samples: [u32; BUCKET_CAP],
    len: usize,
    cursor: usize,
    total_count: usize,
    max_us: u32,
}

impl RingBucket {
    const fn new() -> Self {
        Self {
            samples: [0; BUCKET_CAP],
            len: 0,
            cursor: 0,
            total_count: 0,
            max_us: 0,
        }
    }

    fn push(&mut self, us: u32) {
        self.samples[self.cursor] = us;
        self.cursor = (self.cursor + 1) % BUCKET_CAP;
        if self.len < BUCKET_CAP {
            self.len += 1;
        }
        self.total_count = self.total_count.saturating_add(1);
        if us > self.max_us {
            self.max_us = us;
        }
    }

    fn drain_summary(&mut self, metric: PerfMetric) -> Option<PerfSummary> {
        if self.len == 0 {
            return None;
        }
        let n = self.len;
        let mut sorted = [0u32; BUCKET_CAP];
        sorted[..n].copy_from_slice(&self.samples[..n]);
        sorted[..n].sort_unstable();
        let pct = |num: usize, den: usize| -> u32 {
            let idx = ((n - 1) * num + (den / 2)) / den;
            sorted[idx.min(n - 1)]
        };
        let summary = PerfSummary {
            metric,
            count: self.total_count,
            p50_us: pct(50, 100),
            p95_us: pct(95, 100),
            p99_us: pct(99, 100),
            max_us: self.max_us.max(sorted[n - 1]),
        };
        self.len = 0;
        self.cursor = 0;
        self.total_count = 0;
        self.max_us = 0;
        Some(summary)
    }
}

static PERF_ENABLED: AtomicBool = AtomicBool::new(false);
static PERF_ENV_FORCED: AtomicBool = AtomicBool::new(false);
static FLUSH_INTERVAL_SECS: OnceLock<u64> = OnceLock::new();
static BUCKETS: [Mutex<RingBucket>; PerfMetric::COUNT] =
    [const { Mutex::new(RingBucket::new()) }; PerfMetric::COUNT];

pub fn init_from_env() {
    let forced = std::env::var("DBD_PERF_DIAG")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
    if forced {
        PERF_ENV_FORCED.store(true, Ordering::Relaxed);
        PERF_ENABLED.store(true, Ordering::Relaxed);
    }
}

pub fn flush_interval() -> Duration {
    let secs = *FLUSH_INTERVAL_SECS.get_or_init(|| {
        std::env::var("DBD_PERF_DIAG_INTERVAL_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|s| s.clamp(1, 300))
            .unwrap_or(10)
    });
    Duration::from_secs(secs)
}

#[inline]
pub fn sync_enabled(diag_log_enabled: bool) {
    let on = diag_log_enabled || PERF_ENV_FORCED.load(Ordering::Relaxed);
    if PERF_ENABLED.load(Ordering::Relaxed) != on {
        PERF_ENABLED.store(on, Ordering::Relaxed);
    }
}

#[inline(always)]
pub fn is_enabled() -> bool {
    PERF_ENABLED.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn start() -> Option<Instant> {
    if is_enabled() {
        Some(Instant::now())
    } else {
        None
    }
}

#[inline]
pub fn record(metric: PerfMetric, started: Option<Instant>) {
    let Some(t0) = started else {
        return;
    };
    let us = t0.elapsed().as_micros().min(u32::MAX as u128) as u32;
    record_us(metric, us);
}

#[inline]
pub fn record_us(metric: PerfMetric, us: u32) {
    if !is_enabled() {
        return;
    }
    if let Ok(mut bucket) = BUCKETS[metric as usize].try_lock() {
        bucket.push(us);
    }
}

pub fn drain_summaries() -> Vec<PerfSummary> {
    let mut out = Vec::with_capacity(PerfMetric::COUNT);
    for metric in PerfMetric::ALL {
        let mut guard = BUCKETS[metric as usize]
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(s) = guard.drain_summary(metric) {
            out.push(s);
        }
    }
    out
}

pub fn format_summary_line(elapsed_ms: u64, s: &PerfSummary) -> String {
    format!(
        "[+{elapsed_ms}ms] PERF metric={} n={} p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms\n",
        s.metric.as_code(),
        s.count,
        f64::from(s.p50_us) / 1000.0,
        f64::from(s.p95_us) / 1000.0,
        f64::from(s.p99_us) / 1000.0,
        f64::from(s.max_us) / 1000.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_bucket_computes_exact_percentiles_and_max_and_respects_off_gate() {
        let mut b = RingBucket::new();
        for v in 1..=100u32 {
            b.push(v * 100);
        }
        let s = b.drain_summary(PerfMetric::MainLoop).expect("summary");
        assert_eq!(s.count, 100);
        assert!(s.p50_us >= 4900 && s.p50_us <= 5100, "p50={}", s.p50_us);
        assert!(s.p95_us >= 9400 && s.p95_us <= 9600, "p95={}", s.p95_us);
        assert!(s.p99_us >= 9800 && s.p99_us <= 10000, "p99={}", s.p99_us);
        assert_eq!(s.max_us, 10_000);
        assert!(b.drain_summary(PerfMetric::MainLoop).is_none(), "drain must reset bucket");

        // Overflow ring past BUCKET_CAP and verify `max_us` retains true spike even if overwritten.
        b.push(999_999);
        for _ in 0..(BUCKET_CAP + 32) {
            b.push(200);
        }
        let s2 = b.drain_summary(PerfMetric::Capture).expect("summary2");
        assert_eq!(s2.count, BUCKET_CAP + 33);
        assert_eq!(s2.p50_us, 200);
        assert_eq!(s2.max_us, 999_999);

        let line = format_summary_line(1234, &s);
        assert!(line.contains("PERF metric=main_loop n=100 p50="));
        assert!(line.contains("p95=") && line.contains("p99=") && line.contains("max=10.00ms"));

        // Verify OFF gate returns None for `start()` and drops `record_us` with 0 overhead.
        PERF_ENV_FORCED.store(false, Ordering::Relaxed);
        sync_enabled(false);
        assert!(!is_enabled());
        assert!(start().is_none());
        let _ = drain_summaries();
        record_us(PerfMetric::Render, 420);
        assert!(
            drain_summaries().is_empty(),
            "disabled perf_diag gate must record zero samples"
        );
    }
}
