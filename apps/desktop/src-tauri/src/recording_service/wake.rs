use super::PauseReason;
use crate::lifecycle::SuspendMonitor;
use training_core::{
    capture::{Capture, CaptureError},
    recording::RecordingState,
};

pub(super) struct WakeBoundary {
    monitor: SuspendMonitor,
    #[cfg(test)]
    test_suspend: crate::lifecycle::TestSuspendMonitor,
    reject_through_ms: Option<u64>,
    paused_by_sleep: bool,
    sleeping: bool,
}

impl WakeBoundary {
    pub(super) fn new(input: &super::Shared) -> Self {
        Self {
            monitor: SuspendMonitor::new(input.fence.clone()),
            #[cfg(test)]
            test_suspend: input.test_suspend().clone(),
            reject_through_ms: None,
            paused_by_sleep: false,
            sleeping: false,
        }
    }

    pub(super) fn available(&self) -> bool {
        self.monitor.available()
    }

    pub(super) fn sleeping(&self) -> bool {
        self.sleeping
    }

    pub(super) fn observe(
        &mut self,
        origin: crate::ElapsedClock,
        now_ms: &mut u64,
        capture: &mut Capture,
        error: &mut Option<super::WorkerError>,
    ) -> Result<(), CaptureError> {
        let observed = self.monitor.poll(origin);
        #[cfg(test)]
        let observed = {
            let simulated = self.test_suspend.poll(origin);
            if simulated.sleeping || simulated.slept_ms.is_some() {
                simulated
            } else {
                observed
            }
        };
        *now_ms = observed.now_ms;
        self.sleeping = observed.sleeping;
        if let Some(slept_ms) = observed.slept_ms
            && let Err(cause) = self.system_sleep(*now_ms, slept_ms, capture)
        {
            let _ = capture.interrupt(*now_ms);
            *error = Some((
                super::ErrorKind::Internal,
                "Recording could not save the system-sleep boundary. Confirmed data is retained."
                    .into(),
            ));
            return Err(cause);
        }
        Ok(())
    }

    pub(super) fn system_sleep(
        &mut self,
        wake_ms: u64,
        slept_ms: u64,
        capture: &mut Capture,
    ) -> Result<(), CaptureError> {
        if self.reject_through_ms.is_some_and(|last| wake_ms <= last) {
            return Ok(());
        }
        self.reject_through_ms = Some(wake_ms);
        if matches!(
            capture.recording().state(),
            RecordingState::Recording | RecordingState::Paused
        ) {
            self.paused_by_sleep = true;
        }
        capture.system_sleep(wake_ms, slept_ms)
    }

    pub(super) fn accepts(&self, at_ms: u64) -> bool {
        !self.sleeping() && self.reject_through_ms.is_none_or(|wake| at_ms > wake)
    }

    pub(super) fn clear_pause(&mut self) {
        self.paused_by_sleep = false;
    }

    pub(super) fn pause_reason(&self, capture: &Capture) -> Option<PauseReason> {
        (self.paused_by_sleep && capture.recording().state() == RecordingState::Paused)
            .then_some(PauseReason::SystemSleep)
    }

    pub(super) fn may_resume(&self, at_ms: u64, now: u64, capture: &Capture) -> bool {
        if !self.accepts(at_ms) {
            return false;
        }
        if !self.paused_by_sleep {
            return true;
        }
        capture.sources().clone().tick(now).is_ok_and(|selection| {
            selection.metrics.iter().flatten().any(|metric| {
                self.accepts(metric.sample.received_at_ms)
                    && metric.sample.received_at_ms <= at_ms
                    && metric.valid_until_ms > now
            })
        })
    }
}
