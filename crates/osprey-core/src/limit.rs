//! Speed limiter, shared by every download that uses it.
//!
//! Downloads call [`SpeedLimit::take`] with the bytes they just received.
//! When they are ahead of the allowed rate, `take` waits until they are
//! back on it. The rate can change while downloads run (0 means no
//! limit), and the budget is per second, so short bursts are smoothed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct SpeedLimit {
    bytes_per_sec: AtomicU64,
    /// The moment the bytes received so far are "paid off" at the limit.
    /// Every chunk pushes it forward, so debt is never forgotten.
    clock: Mutex<Instant>,
    /// Tells waiting downloads that the rate is another one now.
    changed: tokio::sync::Notify,
}

/// Unused allowance kept after an idle spell, so a short pause does not
/// turn into a big burst.
const BURST: Duration = Duration::from_millis(250);

impl Default for SpeedLimit {
    fn default() -> Self {
        Self::new(0)
    }
}

impl SpeedLimit {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self {
            bytes_per_sec: AtomicU64::new(bytes_per_sec),
            clock: Mutex::new(Instant::now()),
            changed: tokio::sync::Notify::new(),
        }
    }

    pub fn set(&self, bytes_per_sec: u64) {
        self.bytes_per_sec.store(bytes_per_sec, Ordering::Relaxed);
        *self.clock.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.changed.notify_waiters();
    }

    /// How many bytes to take at a time, at most `most`. Small steps at a
    /// low rate, so no connection waits so long that the server hangs up.
    pub fn step(&self, most: usize) -> usize {
        match self.rate() {
            0 => most,
            rate => usize::try_from(rate / 16)
                .unwrap_or(most)
                .clamp((16 * 1024).min(most), most),
        }
    }

    pub fn rate(&self) -> u64 {
        self.bytes_per_sec.load(Ordering::Relaxed)
    }

    /// How long to wait after receiving `n` more bytes.
    fn delay_for(&self, n: u64) -> Duration {
        let rate = self.rate();
        if rate == 0 {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        let floor = now.checked_sub(BURST).unwrap_or(now);
        if *clock < floor {
            *clock = floor;
        }
        *clock += Duration::from_secs_f64(n as f64 / rate as f64);
        clock.saturating_duration_since(now)
    }

    pub async fn take(&self, n: u64) {
        let changed = self.changed.notified();
        let wait = self.delay_for(n);
        if !wait.is_zero() {
            // The debt was counted at the old rate, so a new one clears it.
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = changed => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_limit_never_waits() {
        let l = SpeedLimit::new(0);
        assert_eq!(l.delay_for(1 << 30), Duration::ZERO);
    }

    #[test]
    fn waits_when_ahead_of_the_rate() {
        let l = SpeedLimit::new(1_000_000);
        // 2 MB at 1 MB/s should take about 2 seconds from the start.
        let d = l.delay_for(2_000_000);
        // A fresh limiter allows a quarter second of burst.
        assert!(
            d > Duration::from_millis(1650) && d <= Duration::from_secs(2),
            "{d:?}"
        );
        l.set(0);
        assert_eq!(l.delay_for(10_000_000), Duration::ZERO);
    }

    #[test]
    fn debt_is_not_forgotten() {
        // Owing 8 s of data must still be owed later, unlike a window
        // that resets and lets the next burst through.
        let l = SpeedLimit::new(100_000);
        let first = l.delay_for(800_000);
        let second = l.delay_for(100_000);
        assert!(second > first, "{first:?} then {second:?}");
    }

    /// Eight connections at 50 KB/s, each with the bytes it takes at once.
    /// Waits used to be cut off at 10 seconds, so the limit did not hold.
    #[tokio::test(start_paused = true)]
    async fn a_low_limit_holds_with_many_connections() {
        let l = std::sync::Arc::new(SpeedLimit::new(50_000));
        let step = l.step(512 * 1024) as u64;
        assert!(step * 8 <= 50_000 * 10, "a wait of {} s", step * 8 / 50_000);
        // Time stands still in this test, so the debt only grows.
        let last = (0..80).map(|_| l.delay_for(step)).max().unwrap();
        let fair = Duration::from_secs_f64(80.0 * step as f64 / 50_000.0);
        assert!(
            last + Duration::from_secs(1) > fair,
            "{last:?}, not {fair:?}"
        );
        let start = tokio::time::Instant::now();
        l.take(1).await;
        assert!(start.elapsed() >= last, "{:?}", start.elapsed());
    }

    #[tokio::test]
    async fn a_new_rate_ends_the_wait() {
        let l = std::sync::Arc::new(SpeedLimit::new(1000));
        let waiting = tokio::spawn({
            let l = l.clone();
            async move { l.take(1_000_000).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        l.set(0);
        let done = tokio::time::timeout(Duration::from_secs(5), waiting).await;
        done.expect("still waiting").unwrap();
    }

    #[tokio::test]
    async fn take_slows_a_burst_down() {
        let l = SpeedLimit::new(200_000);
        let start = Instant::now();
        for _ in 0..4 {
            l.take(25_000).await;
        }
        // 100 KB at 200 KB/s is half a second, minus the burst allowance.
        assert!(
            start.elapsed() >= Duration::from_millis(90),
            "{:?}",
            start.elapsed()
        );
    }
}
