use crate::ftms::MetricSample;
use std::collections::VecDeque;

const WINDOW_MS: u64 = 3_000;

#[derive(Debug, Clone, Default)]
pub(super) struct PowerWindow {
    samples: VecDeque<MetricSample>,
    segment_start_ms: u64,
}

impl PowerWindow {
    pub(super) fn restart(&mut self, now_ms: u64) {
        self.samples.clear();
        self.segment_start_ms = now_ms;
    }

    pub(super) fn update(
        &mut self,
        sample: Option<MetricSample>,
        changed_source: bool,
        now_ms: u64,
    ) {
        if changed_source {
            self.samples.clear();
        }
        let Some(sample) = sample.filter(|s| s.received_at_ms >= self.segment_start_ms) else {
            self.samples.clear();
            return;
        };
        let previous_at = self.samples.back().map(|last| last.received_at_ms);
        if previous_at.is_none_or(|at| sample.received_at_ms > at) {
            if previous_at
                .is_some_and(|at| sample.received_at_ms - at >= super::Metric::Power.freshness_ms())
            {
                self.samples.clear();
            }
            self.samples.push_back(sample);
        }
        // Retain the reading that covers the left edge, even if it arrived before it.
        let start = now_ms.saturating_sub(WINDOW_MS);
        while self
            .samples
            .get(1)
            .is_some_and(|s| s.received_at_ms <= start)
        {
            self.samples.pop_front();
        }
    }

    pub(super) fn average(&self, now_ms: u64) -> Option<f64> {
        let latest = self.samples.back()?;
        let start = now_ms.saturating_sub(WINDOW_MS);
        let mut end = now_ms;
        let mut watt_ms = 0.0;
        for sample in self.samples.iter().rev() {
            let from = sample.received_at_ms.max(start);
            watt_ms += sample.value * (end - from) as f64;
            end = from;
        }
        let covered_ms = now_ms - end;
        Some(if covered_ms == 0 {
            latest.value
        } else {
            watt_ms / covered_ms as f64
        })
    }
}
