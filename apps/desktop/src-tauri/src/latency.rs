//! Opt-in debug diagnostic; no device identity or power series is retained.
use std::{collections::VecDeque, path::PathBuf};

const SAMPLE_LIMIT: usize = 120;
const PENDING_LIMIT: usize = 16;

pub struct LatencyProbe {
    path: PathBuf,
    pending: VecDeque<(String, u64)>,
    samples: Vec<u64>,
    last_offered: Option<u64>,
    dropped: usize,
}

impl LatencyProbe {
    pub fn new(path: PathBuf) -> std::io::Result<Self> {
        let probe = Self {
            path,
            pending: VecDeque::new(),
            samples: Vec::new(),
            last_offered: None,
            dropped: 0,
        };
        probe.write_report()?;
        Ok(probe)
    }

    pub fn offer(&mut self, sequence: &str, received_at_ms: u64) -> bool {
        if self.samples.len() >= SAMPLE_LIMIT || self.last_offered == Some(received_at_ms) {
            return false;
        }
        self.last_offered = Some(received_at_ms);
        if self.pending.len() == PENDING_LIMIT {
            self.pending.pop_front();
            self.dropped += 1;
        }
        self.pending.push_back((sequence.into(), received_at_ms));
        true
    }

    pub fn presented(&mut self, sequence: &str, now_ms: u64) -> std::io::Result<()> {
        let Some(index) = self.pending.iter().position(|(id, _)| id == sequence) else {
            return Ok(());
        };
        let (_, received) = self.pending.remove(index).unwrap();
        if now_ms < received || self.samples.len() >= SAMPLE_LIMIT {
            return Ok(());
        }
        self.samples.push(now_ms - received);
        self.write_report()
    }

    pub fn clear_pending(&mut self) {
        self.pending.clear();
        self.last_offered = None;
    }

    fn write_report(&self) -> std::io::Result<()> {
        let mut sorted = self.samples.clone();
        sorted.sort_unstable();
        let percentile = |percent: usize| {
            sorted
                .get((sorted.len() * percent).div_ceil(100).saturating_sub(1))
                .copied()
        };
        let report = serde_json::json!({
            "method": "host BLE receipt to React effect, two requestAnimationFrame callbacks, and returned IPC acknowledgement; conservative rendering upper-bound proxy, not physical pixel timing",
            "clock": "shared desktop elapsed origin; integer milliseconds",
            "sampleCount": sorted.len(), "targetSamples": SAMPLE_LIMIT,
            "complete": sorted.len() == SAMPLE_LIMIT,
            "minMs": sorted.first(), "medianMs": percentile(50), "p95Ms": percentile(95), "maxMs": sorted.last(),
            "pendingEvictions": self.dropped,
            "limitations": "publishing/coalescing at 250 ms; only offered fresh unique power samples; two animation frames and acknowledgement return included; no sensor-internal latency measured"
        });
        std::fs::write(&self.path, serde_json::to_vec_pretty(&report)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_offered_unique_samples_count_and_storage_is_bounded() {
        let path =
            std::env::temp_dir().join(format!("training-latency-test-{}.json", std::process::id()));
        let mut probe = LatencyProbe::new(path.clone()).unwrap();
        assert!(probe.offer("1", 100));
        assert!(!probe.offer("2", 100));
        probe.presented("unknown", 200).unwrap();
        probe.presented("1", 150).unwrap();
        probe.presented("1", 170).unwrap();
        assert_eq!(probe.samples, [50]);
        for n in 2..=20 {
            probe.offer(&n.to_string(), n * 100);
        }
        assert_eq!(probe.pending.len(), PENDING_LIMIT);
        assert_eq!(probe.dropped, 3);
        probe.clear_pending();
        probe.presented("20", 2100).unwrap();
        for n in 21..=139 {
            assert!(probe.offer(&n.to_string(), n * 100));
            probe.presented(&n.to_string(), n * 100 + 40).unwrap();
        }
        assert!(!probe.offer("140", 14000));
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(report["sampleCount"], SAMPLE_LIMIT);
        assert_eq!(report["complete"], true);
        assert_eq!(report["medianMs"], 40);
        assert_eq!(report["maxMs"], 50);
        std::fs::remove_file(path).unwrap();
    }
}
