use crate::ble::ConnectionInfo;
use training_core::ftms::NotificationLayout;

// Protocol policy selected by read-only identity, never by name/address guesses.
// Evidence and limitations: docs/hardware/d100.md.
pub fn layout(info: &ConnectionInfo) -> NotificationLayout {
    if is_verified_d100(info) {
        NotificationLayout::DeclaredPrefix {
            flags: 0x0040,
            packet_length: 16,
        }
    } else {
        NotificationLayout::Standard
    }
}

/// Only the independently identified, observed firmware enables device quirks.
pub fn is_verified_d100(info: &ConnectionInfo) -> bool {
    matches!(
        (
            info.manufacturer.as_deref(),
            info.model.as_deref(),
            info.firmware.as_deref()
        ),
        (Some("DECATHLON"), Some("355194"), Some("0.108"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_verified_identity_and_firmware_select_the_profile() {
        let mut info = crate::simulator::info();
        info.manufacturer = Some("DECATHLON".into());
        info.model = Some("355194".into());
        info.firmware = Some("0.108".into());
        assert!(matches!(
            layout(&info),
            NotificationLayout::DeclaredPrefix {
                flags: 0x40,
                packet_length: 16
            }
        ));
        assert!(is_verified_d100(&info));
        info.firmware = Some("0.109".into());
        assert!(!is_verified_d100(&info));
        assert_eq!(layout(&info), NotificationLayout::Standard);
        info.firmware = Some("0.108".into());
        info.model = None;
        assert_eq!(layout(&info), NotificationLayout::Standard);
        info.model = Some("355194".into());
        info.manufacturer = Some("Other vendor".into());
        assert_eq!(layout(&info), NotificationLayout::Standard);
        info.manufacturer = None;
        assert_eq!(layout(&info), NotificationLayout::Standard);
    }
}
