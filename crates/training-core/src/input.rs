//! Device-independent input edges. Training actions belong to their existing owners.
pub mod click;
mod power;
pub use power::PowerNudge;

/// Emits one single-button press after a valid all-released state.
/// Reconnect, sleep, malformed input and stream loss must reset this tracker.
#[derive(Debug, Default)]
pub struct ButtonEdges {
    armed: bool,
}
impl ButtonEdges {
    pub fn reset(&mut self) {
        self.armed = false;
    }

    pub fn receive(&mut self, pressed: Option<u16>) -> Option<u16> {
        let armed = self.armed;
        self.armed = pressed == Some(0);
        pressed.filter(|bits| armed && bits.count_ones() == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_reconnect_chords_and_invalid_frames_require_release() {
        let mut edges = ButtonEdges::default();
        assert_eq!(edges.receive(Some(0x1000)), None);
        assert_eq!(edges.receive(Some(0)), None);
        assert_eq!(edges.receive(Some(0x1000)), Some(0x1000));
        assert_eq!(edges.receive(Some(0x1000)), None);
        assert_eq!(edges.receive(Some(0x100)), None);
        assert_eq!(edges.receive(Some(0)), None);
        assert_eq!(edges.receive(Some(0x1100)), None);
        assert_eq!(edges.receive(Some(0x100)), None);
        assert_eq!(edges.receive(Some(0)), None);
        assert_eq!(edges.receive(None), None);
        assert_eq!(edges.receive(Some(0x100)), None);
        assert_eq!(edges.receive(Some(0)), None);
        assert_eq!(edges.receive(Some(0x100)), Some(0x100));
        edges.reset();
        assert_eq!(edges.receive(Some(0x1000)), None);
    }
}
