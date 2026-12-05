//! Select a wireless interface address even when Ethernet or a VPN owns the default route.
use std::{net::Ipv4Addr, process::Command};

#[cfg(target_os = "macos")]
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, NSString};

#[cfg(target_os = "macos")]
pub(super) struct RemoteActivity(Retained<ProtocolObject<dyn NSObjectProtocol>>);

// SAFETY: NSProcessInfo is thread-safe. The token is only passed back to endActivity.
#[cfg(target_os = "macos")]
unsafe impl Send for RemoteActivity {}

#[cfg(target_os = "macos")]
impl RemoteActivity {
    pub(super) fn begin() -> Self {
        Self(autoreleasepool(|_| {
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                &NSString::from_str("Spinbert phone remote connected"),
            )
        }))
    }
}

#[cfg(target_os = "macos")]
impl Drop for RemoteActivity {
    fn drop(&mut self) {
        // SAFETY: The token came from beginActivity on the shared NSProcessInfo.
        autoreleasepool(|_| unsafe { NSProcessInfo::processInfo().endActivity(&self.0) });
    }
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let result = command.args(args).output().ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
}

pub(super) fn laptop_name() -> Option<String> {
    #[cfg(target_os = "macos")]
    let name = output("/usr/sbin/scutil", &["--get", "ComputerName"]);
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(any(target_os = "macos", windows)))]
    let name = std::fs::read_to_string("/etc/hostname").ok();
    name.map(|name| name.trim().to_string())
        .filter(|name| super::valid_name(name))
}

#[cfg(target_os = "macos")]
pub(super) fn wifi_ipv4() -> Option<Ipv4Addr> {
    let ports = output("/usr/sbin/networksetup", &["-listallhardwareports"])?;
    ports
        .split("\n\n")
        .filter(|port| {
            port.lines().any(|line| {
                matches!(
                    line.trim(),
                    "Hardware Port: Wi-Fi" | "Hardware Port: AirPort"
                )
            })
        })
        .filter_map(|port| {
            port.lines()
                .find_map(|line| line.trim().strip_prefix("Device: "))
        })
        .find_map(|device| {
            output("/usr/sbin/ipconfig", &["getifaddr", device])?
                .trim()
                .parse()
                .ok()
        })
}
#[cfg(windows)]
pub(super) fn wifi_ipv4() -> Option<Ipv4Addr> {
    // shortcut: launches PowerShell every two seconds while enabled; use Windows network change notifications if polling cost becomes noticeable.
    output("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command",
        "Get-NetAdapter -Physical | Where-Object { $_.Status -eq 'Up' -and [int]$_.NdisPhysicalMedium -in 1,9 } | ForEach-Object { (Get-NetIPAddress -InterfaceIndex $_.ifIndex -AddressFamily IPv4 -AddressState Preferred).IPAddress }"])?
        .lines().find_map(|line| line.trim().parse().ok())
}
#[cfg(target_os = "linux")]
pub(super) fn wifi_ipv4() -> Option<Ipv4Addr> {
    std::fs::read_dir("/sys/class/net")
        .ok()?
        .flatten()
        .filter(|entry| entry.path().join("wireless").exists())
        .find_map(|entry| {
            let address = output(
                "ip",
                &[
                    "-o",
                    "-4",
                    "addr",
                    "show",
                    "dev",
                    entry.file_name().to_str()?,
                ],
            )?;
            let mut words = address.split_whitespace();
            words.find(|word| *word == "inet")?;
            words.next()?.split('/').next()?.parse().ok()
        })
}
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
pub(super) fn wifi_ipv4() -> Option<Ipv4Addr> {
    None
}

// A locked workstation can keep its sockets open. Detect it independently of laptop window focus.
#[cfg(target_os = "macos")]
pub(super) fn locked() -> Option<bool> {
    parse_macos_lock(output("/usr/sbin/ioreg", &["-n", "Root", "-d1"]).as_deref())
}
#[cfg(any(target_os = "macos", test))]
fn parse_macos_lock(state: Option<&str>) -> Option<bool> {
    let state = state?;
    let console = state
        .lines()
        .find_map(|line| line.trim().strip_prefix("\"IOConsoleLocked\" = "))?;
    match console {
        "Yes" => Some(true),
        "No" => Some(state.contains("\"CGSSessionScreenIsLocked\"=Yes")),
        _ => None,
    }
}
#[cfg(windows)]
pub(super) fn locked() -> Option<bool> {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> *mut c_void;
        fn CloseDesktop(desktop: *mut c_void) -> i32;
    }
    // The user's process loses read access to the input desktop on the secure screen.
    let desktop = unsafe { OpenInputDesktop(0, 0, 1) };
    if desktop.is_null() {
        return None;
    }
    (unsafe { CloseDesktop(desktop) } != 0).then_some(false)
}
#[cfg(target_os = "linux")]
pub(super) fn locked() -> Option<bool> {
    parse_linux_lock(
        output(
            "loginctl",
            &["show-session", "self", "--property=LockedHint", "--value"],
        )
        .as_deref(),
    )
}
#[cfg(any(target_os = "linux", test))]
fn parse_linux_lock(state: Option<&str>) -> Option<bool> {
    match state?.trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
pub(super) fn locked() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_probes_require_recognized_successful_output() {
        assert_eq!(parse_macos_lock(None), None);
        assert_eq!(parse_macos_lock(Some("\"IOConsoleLocked\" = Maybe")), None);
        assert_eq!(parse_macos_lock(Some("+-o Root")), None);
        assert_eq!(
            parse_macos_lock(Some("  \"IOConsoleLocked\" = No")),
            Some(false)
        );
        assert_eq!(
            parse_macos_lock(Some("  \"IOConsoleLocked\" = Yes")),
            Some(true)
        );
        assert_eq!(
            parse_macos_lock(Some(
                "  \"IOConsoleLocked\" = No\n\"CGSSessionScreenIsLocked\"=Yes"
            )),
            Some(true)
        );
        assert_eq!(parse_linux_lock(None), None);
        assert_eq!(parse_linux_lock(Some("off\n")), None);
        assert_eq!(parse_linux_lock(Some("no\n")), Some(false));
        assert_eq!(parse_linux_lock(Some("yes\n")), Some(true));
    }
}
