//! Windows power requests have handle lifetime, not async-worker thread affinity.
use super::{ElapsedClock, SleepIntervals, SleepObservation};
use std::{
    ffi::c_void,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::{Arc, Mutex},
};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE},
    System::{
        Power::{
            DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, POWER_REQUEST_TYPE, PowerClearRequest,
            PowerCreateRequest, PowerRegisterSuspendResumeNotification,
            PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest,
            PowerUnregisterSuspendResumeNotification,
        },
        Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0},
        WindowsProgramming::QueryInterruptTimePrecise,
    },
    UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
    },
};

#[derive(Default)]
pub(crate) struct SleepPrevention {
    request: Option<(OwnedHandle, POWER_REQUEST_TYPE)>,
    failed: bool,
}

impl SleepPrevention {
    pub fn update(&mut self, flag: &str) {
        if self.request.is_some() || self.failed {
            return;
        }
        let kind = match flag {
            "-i" => PowerRequestSystemRequired,
            "-d" => PowerRequestDisplayRequired,
            _ => {
                self.failed = true;
                return;
            }
        };
        let mut reason: Vec<u16> = "Spinbert training session\0".encode_utf16().collect();
        let context = REASON_CONTEXT {
            Version: 0,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        // SAFETY: the version-zero context and NUL-terminated string stay live for the call.
        let handle = unsafe { PowerCreateRequest(&context) };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            self.failed = true;
            return;
        }
        // SAFETY: PowerCreateRequest returned a new kernel handle owned by this guard.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        // SAFETY: the request handle is live and kind is a supported request type.
        if unsafe { PowerSetRequest(handle.as_raw_handle(), kind) } == 0 {
            self.failed = true;
            return;
        }
        self.request = Some((handle, kind));
    }

    fn stop(&mut self) {
        if let Some((handle, kind)) = self.request.take() {
            // SAFETY: one successful Set is paired with one Clear, then OwnedHandle closes it.
            unsafe {
                PowerClearRequest(handle.as_raw_handle(), kind);
            }
        }
    }

    pub fn status(&self) -> &'static str {
        if self.failed {
            "unavailable"
        } else if self.request.is_some() {
            "active"
        } else {
            "inactive"
        }
    }
}

impl Drop for SleepPrevention {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(super) fn continuous_ticks() -> u64 {
    let mut ticks = 0;
    // SAFETY: Windows writes one u64; interrupt time includes system sleep.
    unsafe {
        QueryInterruptTimePrecise(&mut ticks);
    }
    ticks
}

impl SleepIntervals {
    fn observe_windows(&mut self, message: u32, now_ms: u64) {
        let sleeping = match message {
            PBT_APMSUSPEND => true,
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => false,
            _ => return,
        };
        // ResumeAutomatic can be followed by ResumeSuspend. Do not invalidate twice.
        if sleeping != self.started_ms.is_some() {
            self.transition(sleeping, now_ms);
        }
    }
}

struct Context {
    clock: ElapsedClock,
    intervals: Mutex<SleepIntervals>,
}

unsafe extern "system" fn power_changed(
    context: *const c_void,
    message: u32,
    _: *const c_void,
) -> u32 {
    // SAFETY: registration retains this boxed context until unregister drains callbacks.
    let context = unsafe { &*context.cast::<Context>() };
    let mut intervals = context.intervals.lock().unwrap_or_else(|e| e.into_inner());
    // Revoke trainer dispatch synchronously, before Windows can suspend the actor.
    intervals.observe_windows(message, context.clock.elapsed_ms());
    ERROR_SUCCESS
}

pub(crate) struct SuspendMonitor {
    registration: *mut c_void,
    context: Option<Box<Context>>,
}

// SAFETY: the registration has no thread affinity. Windows uses the stable boxed
// context through a Mutex; Drop unregisters and drains callbacks before freeing it.
unsafe impl Send for SuspendMonitor {}

impl SuspendMonitor {
    pub fn new(fence: Arc<crate::control_dispatch::DispatchFence>) -> Self {
        let mut context = Box::new(Context {
            clock: ElapsedClock::now(),
            intervals: Mutex::new(SleepIntervals {
                fence,
                ..Default::default()
            }),
        });
        let parameters = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_changed),
            Context: (&mut *context as *mut Context).cast(),
        };
        let mut registration = ptr::null_mut();
        // SAFETY: callback mode copies parameters and retains the stable boxed context.
        let result = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                (&parameters as *const DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS)
                    .cast_mut()
                    .cast(),
                &mut registration,
            )
        };
        if result != ERROR_SUCCESS {
            return Self {
                registration: ptr::null_mut(),
                context: None,
            };
        }
        Self {
            registration,
            context: Some(context),
        }
    }

    pub fn available(&self) -> bool {
        self.context.is_some()
    }

    pub fn poll(&mut self, origin: ElapsedClock) -> SleepObservation {
        let Some(context) = &self.context else {
            return SleepObservation {
                now_ms: origin.elapsed_ms(),
                slept_ms: None,
                sleeping: false,
            };
        };
        let mut intervals = context.intervals.lock().unwrap_or_else(|e| e.into_inner());
        let ticks = continuous_ticks();
        SleepObservation {
            now_ms: origin.elapsed_at(ticks).as_millis() as u64,
            slept_ms: intervals.take(context.clock.elapsed_at(ticks).as_millis() as u64),
            sleeping: intervals.started_ms.is_some(),
        }
    }
}

impl Drop for SuspendMonitor {
    fn drop(&mut self) {
        if self.context.is_some() {
            // SAFETY: this is our live registration; unregister waits for running callbacks.
            if unsafe { PowerUnregisterSuspendResumeNotification(self.registration as isize) }
                != ERROR_SUCCESS
            {
                // An unexpected OS failure must not leave a callback pointing to freed memory.
                if let Some(context) = self.context.take() {
                    let _ = Box::leak(context);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_power_requests_are_reused_and_released_across_threads() {
        for flag in ["-i", "-d"] {
            let mut guard = SleepPrevention::default();
            assert_eq!(guard.status(), "inactive");
            guard.update(flag);
            assert_eq!(guard.status(), "active");
            let handle = guard.request.as_ref().unwrap().0.as_raw_handle();
            guard.update(flag);
            assert_eq!(guard.request.as_ref().unwrap().0.as_raw_handle(), handle);
            std::thread::spawn(move || {
                guard.stop();
                assert_eq!(guard.status(), "inactive");
            })
            .join()
            .unwrap();
        }
    }

    #[test]
    fn failed_power_request_is_not_reported_as_available() {
        let mut guard = SleepPrevention::default();
        guard.update("unsupported");
        assert_eq!(guard.status(), "unavailable");
        assert!(guard.request.is_none());
    }

    #[test]
    fn notifications_credit_sleep_once_and_revoke_control_before_poll() {
        let mut intervals = SleepIntervals::default();
        let fence = intervals.fence.clone();
        let revision = fence.revision().unwrap();
        intervals.observe_windows(0, 100);
        assert_eq!(fence.revision(), Some(revision));
        intervals.observe_windows(PBT_APMSUSPEND, 1000);
        assert!(fence.revision().is_none());
        intervals.observe_windows(PBT_APMSUSPEND, 2000);
        assert_eq!(intervals.take(3000), Some(2000));
        assert_eq!(intervals.take(3100), None);
        intervals.observe_windows(PBT_APMRESUMEAUTOMATIC, 6000);
        assert!(fence.arm(revision).is_none());
        let after_wake = fence.revision();
        intervals.observe_windows(PBT_APMRESUMESUSPEND, 6100);
        assert_eq!(fence.revision(), after_wake);
        assert_eq!(intervals.take(6200), Some(3000));
        assert_eq!(intervals.take(6300), None);
    }

    #[test]
    fn delayed_actor_observes_complete_sleep_and_next_pending_sleep() {
        let mut intervals = SleepIntervals::default();
        intervals.observe_windows(PBT_APMSUSPEND, 1000);
        intervals.observe_windows(PBT_APMRESUMEAUTOMATIC, 2000);
        intervals.observe_windows(PBT_APMSUSPEND, 3000);
        assert_eq!(intervals.take(8000), Some(6000));
        intervals.observe_windows(PBT_APMRESUMEAUTOMATIC, 9000);
        assert_eq!(intervals.take(9100), Some(1000));
    }

    #[test]
    fn native_registration_and_callback_work_without_sleeping_the_pc() {
        for _ in 0..3 {
            let fence = Arc::<crate::control_dispatch::DispatchFence>::default();
            let mut monitor = SuspendMonitor::new(fence.clone());
            assert!(monitor.available());
            let origin = ElapsedClock::now();
            assert_eq!(monitor.poll(origin).slept_ms, None);
            let context = (&**monitor.context.as_ref().unwrap() as *const Context).cast();
            // SAFETY: exercise the registered callback with its actual live context.
            unsafe {
                power_changed(context, PBT_APMSUSPEND, ptr::null());
            }
            assert!(fence.revision().is_none());
            assert!(monitor.poll(origin).sleeping);
            unsafe {
                power_changed(context, PBT_APMRESUMEAUTOMATIC, ptr::null());
            }
            let wake = monitor.poll(origin);
            assert!(!wake.sleeping);
            assert!(wake.slept_ms.is_some());
            assert_eq!(monitor.poll(origin).slept_ms, None);
            std::thread::spawn(move || drop(monitor)).join().unwrap();
        }
    }

    #[test]
    fn windows_clock_converts_sleep_inclusive_ticks_without_overflow() {
        let clock = ElapsedClock { origin: 10_000_000 };
        assert_eq!(
            clock.elapsed_at(30_000_001),
            std::time::Duration::new(2, 100)
        );
        assert_eq!(clock.elapsed_at(0), std::time::Duration::ZERO);
        assert!(ElapsedClock::now().elapsed_ms() < 1000);
    }
}
