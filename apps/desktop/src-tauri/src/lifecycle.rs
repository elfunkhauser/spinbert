//! Desktop-only idle sleep inhibition and suspend observation.
#[cfg(not(windows))]
use std::process::Child;
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{SleepPrevention, SuspendMonitor};

#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct SleepPrevention {
    child: Option<Child>,
    failed: bool,
}
#[cfg(not(windows))]
impl SleepPrevention {
    pub fn update(&mut self, flag: &str) {
        if self.child.is_none() && !self.failed {
            #[cfg(target_os = "macos")]
            match Command::new("/usr/bin/caffeinate")
                .args([flag, "-w", &std::process::id().to_string()])
                .env_remove("SPINBERT_STRAVA_INSTALLATION_TOKEN")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => self.child = Some(child),
                Err(_) => self.failed = true,
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = flag;
                self.failed = true;
            }
        }
        if self
            .child
            .as_mut()
            .is_some_and(|child| !matches!(child.try_wait(), Ok(None)))
        {
            self.stop();
            self.failed = true;
        }
    }
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn status(&self) -> &'static str {
        if self.failed {
            "unavailable"
        } else if self.child.is_some() {
            "active"
        } else {
            "inactive"
        }
    }
}
#[cfg(not(windows))]
impl Drop for SleepPrevention {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One receipt/recording origin, including system sleep on supported platforms.
#[derive(Debug, Clone, Copy)]
pub struct ElapsedClock {
    #[cfg(target_vendor = "apple")]
    origin: u64,
    #[cfg(target_vendor = "apple")]
    scale: (u32, u32),
    #[cfg(windows)]
    origin: u64,
    #[cfg(not(any(target_vendor = "apple", target_os = "android", windows)))]
    origin: std::time::Instant,
    #[cfg(target_os = "android")]
    origin: std::time::Duration,
}
impl ElapsedClock {
    pub fn now() -> Self {
        #[cfg(target_vendor = "apple")]
        {
            #[repr(C)]
            struct Timebase {
                numer: u32,
                denom: u32,
            }
            unsafe extern "C" {
                fn mach_timebase_info(info: *mut Timebase) -> i32;
            }
            let mut info = Timebase { numer: 0, denom: 0 };
            // SAFETY: macOS fills the documented two-u32 C-layout value.
            let result = unsafe { mach_timebase_info(&mut info) };
            assert!(
                result == 0 && info.denom != 0,
                "macOS monotonic timebase unavailable"
            );
            Self {
                origin: continuous_ticks(),
                scale: (info.numer, info.denom),
            }
        }
        #[cfg(target_os = "android")]
        {
            Self {
                origin: boot_time(),
            }
        }
        #[cfg(windows)]
        {
            Self {
                origin: windows::continuous_ticks(),
            }
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "android", windows)))]
        {
            Self {
                origin: std::time::Instant::now(),
            }
        }
    }
    pub fn elapsed_ms(self) -> u64 {
        self.elapsed().as_millis() as u64
    }
    pub fn elapsed(self) -> std::time::Duration {
        #[cfg(target_vendor = "apple")]
        {
            self.elapsed_at(continuous_ticks())
        }
        #[cfg(target_os = "android")]
        {
            boot_time().saturating_sub(self.origin)
        }
        #[cfg(windows)]
        {
            self.elapsed_at(windows::continuous_ticks())
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "android", windows)))]
        {
            self.origin.elapsed()
        }
    }
    #[cfg(windows)]
    fn elapsed_at(self, ticks: u64) -> std::time::Duration {
        // Windows interrupt time is measured in 100 ns units and includes suspend.
        let ticks = ticks.saturating_sub(self.origin);
        std::time::Duration::new(ticks / 10_000_000, ((ticks % 10_000_000) * 100) as u32)
    }
    #[cfg(target_vendor = "apple")]
    fn elapsed_at(self, ticks: u64) -> std::time::Duration {
        let ns = u128::from(ticks.saturating_sub(self.origin)) * u128::from(self.scale.0)
            / u128::from(self.scale.1);
        std::time::Duration::from_nanos(u64::try_from(ns).unwrap_or(u64::MAX))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SleepObservation {
    pub now_ms: u64,
    pub slept_ms: Option<u64>,
    pub sleeping: bool,
}
#[cfg(target_vendor = "apple")]
fn continuous_ticks() -> u64 {
    unsafe extern "C" {
        fn mach_continuous_time() -> u64;
    }
    // SAFETY: the argument-free macOS clock has no ownership requirements.
    unsafe { mach_continuous_time() }
}

#[cfg(target_os = "android")]
fn boot_time() -> std::time::Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: time points to a writable timespec. CLOCK_BOOTTIME includes device sleep.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) },
        0
    );
    std::time::Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[cfg(any(target_os = "macos", windows, test))]
#[derive(Default)]
struct SleepIntervals {
    fence: std::sync::Arc<crate::control_dispatch::DispatchFence>,
    started_ms: Option<u64>,
    pending_ms: Option<u64>,
    entry_pending: bool,
    credited_ms: u64,
}
#[cfg(any(target_os = "macos", windows, test))]
impl SleepIntervals {
    fn transition(&mut self, sleeping: bool, now_ms: u64) {
        self.fence.system_sleep(sleeping);
        if sleeping {
            if self.started_ms.is_none() {
                self.started_ms = Some(now_ms);
                self.entry_pending = true;
                self.credited_ms = 0;
            }
        } else if let Some(started) = self.started_ms.take() {
            let elapsed = now_ms
                .saturating_sub(started)
                .saturating_sub(self.credited_ms);
            self.pending_ms = Some(self.pending_ms.unwrap_or(0).saturating_add(elapsed));
        }
    }
    fn take(&mut self, now_ms: u64) -> Option<u64> {
        let mut slept = self.pending_ms.take();
        if self.entry_pending {
            self.entry_pending = false;
            if let Some(started) = self.started_ms {
                let elapsed = now_ms.saturating_sub(started);
                slept = Some(
                    slept
                        .unwrap_or(0)
                        .saturating_add(elapsed.saturating_sub(self.credited_ms)),
                );
                self.credited_ms = elapsed;
            }
        }
        slept
    }
}

#[cfg(target_os = "macos")]
pub(crate) use system_power::SuspendMonitor;

#[cfg(target_os = "macos")]
mod system_power {
    use super::{ElapsedClock, SleepIntervals, SleepObservation, continuous_ticks};
    use std::{
        ffi::{c_char, c_void},
        ptr,
        sync::Mutex,
    };

    const CAN_SLEEP: u32 = 0xe000_0270;
    const WILL_SLEEP: u32 = 0xe000_0280;
    const HAS_POWERED_ON: u32 = 0xe000_0300;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IORegisterForSystemPower(
            context: *mut c_void,
            port: *mut *mut c_void,
            callback: extern "C" fn(*mut c_void, u32, u32, *mut c_void),
            notifier: *mut u32,
        ) -> u32;
        fn IOAllowPowerChange(connection: u32, notification: isize) -> i32;
        fn IODeregisterForSystemPower(notifier: *mut u32) -> i32;
        fn IOServiceClose(connection: u32) -> i32;
        fn IONotificationPortSetDispatchQueue(port: *mut c_void, queue: *mut c_void);
        fn IONotificationPortDestroy(port: *mut c_void);
    }
    unsafe extern "C" {
        fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut c_void;
        fn dispatch_sync_f(
            queue: *mut c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
        fn dispatch_release(object: *mut c_void);
    }

    impl SleepIntervals {
        fn observe(&mut self, message: u32, now_ms: u64) {
            match message {
                WILL_SLEEP => self.transition(true, now_ms),
                HAS_POWERED_ON => self.transition(false, now_ms),
                _ => {}
            }
        }
    }

    struct Context {
        connection: u32,
        clock: ElapsedClock,
        intervals: Mutex<SleepIntervals>,
    }
    extern "C" fn power_changed(context: *mut c_void, _: u32, message: u32, argument: *mut c_void) {
        // SAFETY: registration owns this boxed context until cancellation and queue drain finish.
        let context = unsafe { &*context.cast::<Context>() };
        if !matches!(message, CAN_SLEEP | WILL_SLEEP | HAS_POWERED_ON) {
            return;
        }
        let mut intervals = context.intervals.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = context.clock.elapsed_ms();
        intervals.observe(message, now_ms);
        if matches!(message, CAN_SLEEP | WILL_SLEEP) {
            // SAFETY: IOKit requires acknowledgement. Keep the interval lock through
            // acknowledgement so a poll cannot sample time across an acknowledged sleep.
            unsafe {
                IOAllowPowerChange(context.connection, argument as isize);
            }
        }
    }
    extern "C" fn drained(_: *mut c_void) {}

    struct Registration {
        context: Box<Context>,
        port: *mut c_void,
        queue: *mut c_void,
        notifier: u32,
    }
    // SAFETY: these owned IOKit/dispatch handles have no thread affinity. Only the
    // private serial queue invokes the callback; its shared state is behind Mutex.
    // Drop can run on an actor worker and cancels/drains that queue before freeing context.
    unsafe impl Send for Registration {}
    impl Registration {
        fn new(fence: std::sync::Arc<crate::control_dispatch::DispatchFence>) -> Option<Self> {
            let mut registration = Self {
                context: Box::new(Context {
                    connection: 0,
                    clock: ElapsedClock::now(),
                    intervals: Mutex::new(SleepIntervals {
                        fence,
                        ..Default::default()
                    }),
                }),
                port: ptr::null_mut(),
                queue: ptr::null_mut(),
                notifier: 0,
            };
            // SAFETY: a null attribute creates a private serial queue; the label is static C text.
            registration.queue =
                unsafe { dispatch_queue_create(c"training.system-power".as_ptr(), ptr::null()) };
            if registration.queue.is_null() {
                return None;
            }
            // SAFETY: IOKit writes its owned handles; the stable boxed context is not
            // dispatched until the queue is installed below, after connection is set.
            registration.context.connection = unsafe {
                IORegisterForSystemPower(
                    (&mut *registration.context as *mut Context).cast(),
                    &mut registration.port,
                    power_changed,
                    &mut registration.notifier,
                )
            };
            if registration.context.connection == 0 || registration.port.is_null() {
                return None;
            }
            // SAFETY: both owned handles are live; callbacks now use the initialized context.
            unsafe {
                IONotificationPortSetDispatchQueue(registration.port, registration.queue);
            }
            Some(registration)
        }
    }
    impl Drop for Registration {
        fn drop(&mut self) {
            // SAFETY: removing the queue cancels its dispatch source and prevents new
            // handler invocations. Sync on this private queue drains any running handler.
            // The callback never owns/drops Registration, so this cannot sync onto itself.
            unsafe {
                if !self.port.is_null() {
                    IONotificationPortSetDispatchQueue(self.port, ptr::null_mut());
                }
                if !self.queue.is_null() {
                    dispatch_sync_f(self.queue, ptr::null_mut(), drained);
                }
                if self.notifier != 0 {
                    IODeregisterForSystemPower(&mut self.notifier);
                }
                if self.context.connection != 0 {
                    IOServiceClose(self.context.connection);
                }
                if !self.port.is_null() {
                    IONotificationPortDestroy(self.port);
                }
                if !self.queue.is_null() {
                    dispatch_release(self.queue);
                }
            }
        }
    }

    pub(crate) struct SuspendMonitor {
        registration: Option<Registration>,
    }
    impl SuspendMonitor {
        pub fn new(fence: std::sync::Arc<crate::control_dispatch::DispatchFence>) -> Self {
            Self {
                registration: Registration::new(fence),
            }
        }
        pub fn available(&self) -> bool {
            self.registration.is_some()
        }
        /// Time, sleep credit and state share one lock and one native clock read.
        pub fn poll(&mut self, origin: ElapsedClock) -> SleepObservation {
            let Some(registration) = &self.registration else {
                return SleepObservation {
                    now_ms: origin.elapsed_ms(),
                    slept_ms: None,
                    sleeping: false,
                };
            };
            let context = &registration.context;
            let mut intervals = context.intervals.lock().unwrap_or_else(|e| e.into_inner());
            let ticks = continuous_ticks();
            SleepObservation {
                now_ms: origin.elapsed_at(ticks).as_millis() as u64,
                slept_ms: intervals.take(context.clock.elapsed_at(ticks).as_millis() as u64),
                sleeping: intervals.started_ms.is_some(),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn sleep_events_define_intervals_without_clock_delta_or_duration_threshold() {
            let mut intervals = SleepIntervals::default();
            intervals.observe(CAN_SLEEP, 100);
            intervals.observe(HAS_POWERED_ON, 200);
            assert_eq!(intervals.take(200), None);
            intervals.observe(WILL_SLEEP, 1000);
            intervals.observe(HAS_POWERED_ON, 1100);
            assert_eq!(intervals.take(1100), Some(100));
            assert_eq!(intervals.take(1200), None);
        }
        #[test]
        fn repeated_sleep_and_wake_notifications_do_not_duplicate_time() {
            let mut intervals = SleepIntervals::default();
            intervals.observe(WILL_SLEEP, 1000);
            intervals.observe(WILL_SLEEP, 2000);
            intervals.observe(HAS_POWERED_ON, 5000);
            intervals.observe(HAS_POWERED_ON, 6000);
            intervals.observe(WILL_SLEEP, 7000);
            intervals.observe(HAS_POWERED_ON, 9000);
            assert_eq!(intervals.take(9000), Some(6000));
        }
        #[test]
        fn unrelated_notifications_and_incomplete_sleep_do_not_report_wake() {
            let mut intervals = SleepIntervals::default();
            intervals.observe(0, 1000);
            intervals.observe(0xe000_0320, 2000);
            assert_eq!(intervals.pending_ms, None);
            intervals.observe(WILL_SLEEP, 3000);
            assert_eq!(intervals.pending_ms, None);
        }
        #[test]
        fn pending_sleep_is_observed_before_delayed_wake_and_only_once() {
            let mut intervals = SleepIntervals::default();
            intervals.observe(WILL_SLEEP, 1000);
            assert_eq!(intervals.take(61_000), Some(60_000));
            assert!(intervals.started_ms.is_some());
            assert_eq!(intervals.take(61_100), None);
            intervals.observe(HAS_POWERED_ON, 65_000);
            assert!(intervals.started_ms.is_none());
            assert_eq!(intervals.take(65_000), Some(4000));
            assert_eq!(intervals.take(65_100), None);
        }
        #[test]
        fn completed_sleep_deducts_credit_already_reported_on_entry() {
            let mut intervals = SleepIntervals::default();
            intervals.observe(WILL_SLEEP, 1000);
            assert_eq!(intervals.take(1100), Some(100));
            intervals.observe(HAS_POWERED_ON, 61_000);
            assert_eq!(intervals.take(61_200), Some(59_900));
        }
        #[test]
        fn completed_and_new_ongoing_sleep_are_credited_in_one_observation() {
            let mut intervals = SleepIntervals::default();
            intervals.observe(WILL_SLEEP, 1000);
            intervals.observe(HAS_POWERED_ON, 2000);
            intervals.observe(WILL_SLEEP, 3000);
            assert_eq!(intervals.take(63_000), Some(61_000));
            assert_eq!(intervals.take(63_100), None);
            intervals.observe(HAS_POWERED_ON, 64_000);
            assert_eq!(intervals.take(65_000), Some(1000));
        }
        #[test]
        fn sleep_event_revokes_dispatch_before_polling_and_wake_never_rearms() {
            let mut intervals = SleepIntervals::default();
            let fence = intervals.fence.clone();
            let before_sleep = fence.revision().unwrap();
            let permit = fence.arm(before_sleep).unwrap();
            intervals.observe(CAN_SLEEP, 100);
            assert_eq!(fence.revision(), Some(before_sleep));
            intervals.observe(WILL_SLEEP, 200);
            assert!(fence.revision().is_none());
            assert!(fence.arm(before_sleep).is_none());
            intervals.observe(HAS_POWERED_ON, 1000);
            assert!(fence.arm(before_sleep).is_none());
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            assert_eq!(
                runtime.block_on(fence.submit(
                    permit,
                    training_core::ftms::procedure::Command::Power(183),
                    async {}
                )),
                Err(crate::control_dispatch::DispatchError::NotSubmitted)
            );
            assert_eq!(intervals.take(1000), Some(800));
        }

        #[test]
        fn native_registration_is_available_and_can_be_repeatedly_dropped() {
            for _ in 0..3 {
                let mut monitor = SuspendMonitor::new(std::sync::Arc::default());
                assert!(monitor.available());
                let observation = monitor.poll(ElapsedClock::now());
                assert!(!observation.sleeping);
                assert_eq!(observation.slept_ms, None);
            }
        }
    }
}
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct TestSuspendMonitor(std::sync::Arc<std::sync::Mutex<SleepIntervals>>);

#[cfg(test)]
impl TestSuspendMonitor {
    pub fn new(fence: std::sync::Arc<crate::control_dispatch::DispatchFence>) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(SleepIntervals {
            fence,
            ..Default::default()
        })))
    }

    pub fn set_suspended(&self, suspended: bool, origin: ElapsedClock) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .transition(suspended, origin.elapsed_ms());
    }

    pub fn poll(&self, origin: ElapsedClock) -> SleepObservation {
        let mut intervals = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now_ms = origin.elapsed_ms();
        SleepObservation {
            now_ms,
            slept_ms: intervals.take(now_ms),
            sleeping: intervals.started_ms.is_some(),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) struct SuspendMonitor;
#[cfg(not(any(target_os = "macos", windows)))]
impl SuspendMonitor {
    pub fn new(_fence: std::sync::Arc<crate::control_dispatch::DispatchFence>) -> Self {
        Self
    }
    pub fn available(&self) -> bool {
        false
    }
    pub fn poll(&mut self, origin: ElapsedClock) -> SleepObservation {
        SleepObservation {
            now_ms: origin.elapsed_ms(),
            slept_ms: None,
            sleeping: false,
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn idle_sleep_process_is_reused_and_released() {
        let mut prevention = SleepPrevention::default();
        prevention.update("-i");
        assert_eq!(prevention.status(), "active");
        let pid = prevention.child.as_ref().unwrap().id();
        prevention.update("-i");
        assert_eq!(prevention.child.as_ref().unwrap().id(), pid);
        prevention.stop();
        assert_eq!(prevention.status(), "inactive");
        assert!(prevention.child.is_none());
        assert_eq!(
            SuspendMonitor::new(std::sync::Arc::default())
                .poll(ElapsedClock::now())
                .slept_ms,
            None
        );
    }
}
