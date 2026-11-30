//! `system.usage`: the host's CPU, memory, load, and uptime
//! (`docs/usage.md`).
//!
//! One sampler serves every caller. It reads the host once a step while
//! somebody is asking, keeps the newest samples for charts, and stops a
//! few steps after the last call. A reading comes from the platform
//! adapter, which starts no program.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use api::{RpcError, code};
use platform::usage::{Reading, cpu_shares, read};

/// How often the sampler reads the host.
pub const STEP: Duration = Duration::from_millis(1000);
/// How long after the last call the sampler keeps going.
const IDLE: Duration = Duration::from_millis(5000);
/// Samples kept: ten minutes at one a second.
const KEPT: usize = 600;
/// How long a first sample measures the CPU over, when no sampler runs.
const FIRST: Duration = Duration::from_millis(200);

#[derive(Debug)]
struct Inner {
    samples: VecDeque<api::UsageSample>,
    running: bool,
    asked: Instant,
}

/// The sampler's state, shared by the callers and its task.
#[derive(Debug)]
pub struct Usage {
    inner: Mutex<Inner>,
}

impl Default for Usage {
    fn default() -> Usage {
        Usage {
            inner: Mutex::new(Inner {
                samples: VecDeque::new(),
                running: false,
                asked: Instant::now(),
            }),
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A sample from two readings: the CPU shares are of the time between.
fn sample(earlier: &Reading, later: &Reading) -> api::UsageSample {
    let (cpu, cores) = cpu_shares(&earlier.cores, &later.cores).unwrap_or_default();
    api::UsageSample {
        time_unix_ms: now_ms(),
        cpu,
        cores,
        memory_used: later.memory_used,
        memory_total: later.memory_total,
        load1: later.load[0],
        load5: later.load[1],
        load15: later.load[2],
        uptime_s: later.uptime_s,
    }
}

fn unsupported() -> RpcError {
    RpcError::new(
        code::UNAVAILABLE,
        "host usage cannot be read on this system",
    )
}

impl Usage {
    fn push(&self, s: api::UsageSample) {
        if let Ok(mut i) = self.inner.lock() {
            if i.samples.len() == KEPT {
                i.samples.pop_front();
            }
            i.samples.push_back(s);
        }
    }

    /// Read the host every step until nobody has asked for a while.
    async fn run(self: Arc<Self>) {
        let Some(mut earlier) = read() else {
            if let Ok(mut i) = self.inner.lock() {
                i.running = false;
            }
            return;
        };
        loop {
            tokio::time::sleep(STEP).await;
            if let Some(later) = read() {
                self.push(sample(&earlier, &later));
                earlier = later;
            }
            // Decided under the lock a caller takes to ask, so a caller
            // either finds the sampler running or starts another.
            let Ok(mut i) = self.inner.lock() else { return };
            if i.asked.elapsed() > IDLE {
                i.running = false;
                return;
            }
        }
    }

    /// `system.usage`.
    pub async fn get(
        self: &Arc<Self>,
        p: api::SystemUsageRequest,
    ) -> Result<api::SystemUsage, RpcError> {
        let start = {
            let mut i = self
                .inner
                .lock()
                .map_err(|_| RpcError::new(code::INTERNAL, "usage poisoned"))?;
            if p.once {
                false
            } else {
                i.asked = Instant::now();
                !std::mem::replace(&mut i.running, true)
            }
        };
        if start {
            tokio::spawn(self.clone().run());
        }
        // With nothing kept that is fresh, measure now: over a short
        // while, since a CPU share needs two readings.
        let fresh = |i: &Inner| {
            i.samples
                .back()
                .filter(|s| now_ms().saturating_sub(s.time_unix_ms) < 2 * STEP.as_millis() as u64)
                .cloned()
        };
        let kept = self.inner.lock().ok().and_then(|i| fresh(&i));
        let latest = match kept {
            Some(s) => s,
            None => {
                let earlier = read().ok_or_else(unsupported)?;
                tokio::time::sleep(FIRST).await;
                let later = read().ok_or_else(unsupported)?;
                let s = sample(&earlier, &later);
                // A sampler that just started has nothing yet: this is its
                // first sample too.
                if !p.once {
                    self.push(s.clone());
                }
                s
            }
        };
        let i = self
            .inner
            .lock()
            .map_err(|_| RpcError::new(code::INTERNAL, "usage poisoned"))?;
        let want = p.history.unwrap_or(0).min(KEPT as u32) as usize;
        let samples = i
            .samples
            .iter()
            .skip(i.samples.len().saturating_sub(want))
            .cloned()
            .collect();
        Ok(api::SystemUsage {
            latest: Some(latest),
            samples,
            step_ms: STEP.as_millis() as u32,
            sampling: i.running,
        })
    }
}
