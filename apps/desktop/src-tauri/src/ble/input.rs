//! Click transport only. Application actions use the existing frontend/native commands.
use super::*;
use btleplug::api::WriteType;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tauri::ipc::Channel;

pub const ACTIVATION: [&[u8]; 3] = [b"RideOn\x02\x03", &[0, 8, 0], &[0, 8, 16]];
pub(super) const CLICK_NOTIFY: u128 = 0x00000002_19ca_4651_86e5_fa29dcdd09d1;
pub(super) const CLICK_RX: u128 = 0x00000003_19ca_4651_86e5_fa29dcdd09d1;
pub(super) const CLICK_INDICATE: u128 = 0x00000004_19ca_4651_86e5_fa29dcdd09d1;
pub(super) const ACTIVATION_SPACING: Duration = Duration::from_millis(100);
const IDS: [&str; 2] = ["input-left", "input-right"];

pub(super) fn activation_write_type(properties: CharPropFlags) -> Option<WriteType> {
    if properties.contains(CharPropFlags::WRITE) {
        Some(WriteType::WithResponse)
    } else {
        properties
            .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
            .then_some(WriteType::WithoutResponse)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum InputButton {
    Left,
    Up,
    Right,
    Down,
    Plus,
    Minus,
    A,
    B,
    Y,
    Z,
}
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum InputEvent {
    Ready {
        device_ids: (Option<String>, String),
    },
    SideConnected {
        side: Side,
    },
    SideInput {
        side: Side,
    },
    LeftUnavailable {
        disconnected: bool,
    },
    Button {
        button: InputButton,
        received_at_ms: String,
    },
    Disconnected {
        message: String,
    },
}
impl BleTransport {
    pub(super) fn retire_input(&self, message: &str) {
        if let Some((_, live, events)) = &self.input_live
            && live.swap(false, Ordering::SeqCst)
        {
            let _ = events.send(InputEvent::Disconnected {
                message: message.into(),
            });
        }
    }

    pub async fn disconnect_input_owner(&mut self, id: &str) -> Result<(), BleError> {
        if self
            .input_live
            .as_ref()
            .is_some_and(|(owner, _, _)| owner == id)
        {
            self.disconnect_input().await
        } else {
            Ok(())
        }
    }
    pub async fn disconnect_input(&mut self) -> Result<(), BleError> {
        self.retire_input("Remote disconnected.");
        self.input_live = None;
        let mut error = None;
        for id in IDS {
            if let Err(cause) = self.disconnect_device(id).await {
                error = Some(cause);
            }
        }
        error.map_or(Ok(()), Err)
    }
    pub async fn connect_input(
        &mut self,
        id: String,
        events: Channel<InputEvent>,
        remembered: Option<(Option<String>, String)>,
    ) -> Result<(), String> {
        self.disconnect_input()
            .await
            .map_err(|error| error.to_string())?;
        let live = Arc::new(AtomicBool::new(true));
        self.input_live = Some((id, live.clone(), events.clone()));
        let result = self
            .setup_input(events, live.clone(), remembered.as_ref())
            .await;
        if result.is_err() {
            live.store(false, Ordering::SeqCst);
            let _ = self.disconnect_input().await;
        }
        result
    }
    async fn setup_input(
        &mut self,
        events: Channel<InputEvent>,
        live: Arc<AtomicBool>,
        remembered: Option<&(Option<String>, String)>,
    ) -> Result<(), String> {
        let adapter = &self.adapter;
        let candidates = select_inputs(
            discover_controllers(adapter)
                .await
                .map_err(|e| e.to_string())?,
            |side, peripheral| {
                remembered.is_none_or(|ids| {
                    let expected = match side {
                        Side::Left => ids.0.as_ref(),
                        Side::Right => Some(&ids.1),
                    };
                    expected.is_some_and(|id| {
                        *id == device_id(&self.install_salt, &peripheral.id().to_string())
                    })
                })
            },
        )
        .map_err(|error| {
            if error == BleError::Unsupported {
                "More than one controller pair found. Keep only your intended pair awake.".into()
            } else {
                error.to_string()
            }
        })?;
        let right = candidates.iter().find(|(side, _)| *side == Side::Right)
            .ok_or("Right Click not found. Wake the right controller and disconnect it from other apps.")?;
        let mut device_ids = (
            remembered.and_then(|ids| ids.0.clone()),
            device_id(&self.install_salt, &right.1.id().to_string()),
        );
        let mut streams = Vec::new();
        for (side, peripheral) in candidates {
            let lifecycle = operation(adapter.events())
                .await
                .map_err(|e| e.to_string())?;
            let id = side.id();
            self.active.insert(
                id.into(),
                ActiveConnection {
                    peripheral: peripheral.clone(),
                    control: None,
                    characteristics: Vec::new(),
                    task: None,
                },
            );
            let setup = activate_pod(
                &peripheral,
                &mut self.active.get_mut(id).unwrap().characteristics,
            )
            .await;
            let (notify, notifications) = match setup {
                Ok(stream) => stream,
                Err(_) if side == Side::Left => {
                    let subscriptions = &self.active[id].characteristics;
                    disconnect_peripheral(&peripheral, subscriptions)
                        .await
                        .map_err(|e| e.to_string())?;
                    self.active.remove(id);
                    continue;
                }
                Err(error) => return Err(error),
            };
            if side == Side::Left {
                device_ids.0 = Some(device_id(&self.install_salt, &peripheral.id().to_string()));
            }
            events
                .send(InputEvent::SideConnected { side })
                .map_err(|_| "Remote input receiver closed.")?;
            streams.push((side, peripheral, notify, notifications, lifecycle));
        }
        let clock = training_desktop::ElapsedClock::now();
        // Discard notifications queued while either controller was being configured.
        for (_, _, _, notifications, _) in &mut streams {
            for count in 0..512 {
                if notifications.next().now_or_never().flatten().is_none() {
                    break;
                }
                if count == 511 {
                    return Err(
                        "Controller input flooded during setup. Release the buttons and retry."
                            .into(),
                    );
                }
            }
        }
        let ready_at = clock.elapsed();
        events
            .send(InputEvent::Ready { device_ids })
            .map_err(|_| "Remote input receiver closed.")?;
        for (side, peripheral, notify, mut notifications, mut lifecycle) in streams {
            let live = live.clone();
            let events = events.clone();
            let subscriptions = self.active[side.id()].characteristics.clone();
            let task_peripheral = peripheral.clone();
            let task = tauri::async_runtime::spawn(async move {
                let mut edges = training_core::input::ButtonEdges::default();
                let mut previous = None;
                let mut tick = tokio::time::interval(Duration::from_millis(100));
                let mut last_loop = ready_at;
                let mut lost_left = false;
                let reason = loop {
                    if !live.load(Ordering::SeqCst) {
                        break "Remote disconnected.";
                    }
                    if clock.elapsed().saturating_sub(last_loop) > Duration::from_secs(2) {
                        break "Remote input interrupted by sleep or a scheduling gap. Reconnect the controllers.";
                    }
                    last_loop = clock.elapsed();
                    tokio::select! {
                        packet = notifications.next() => {
                            if clock.elapsed().saturating_sub(last_loop) > Duration::from_secs(2) { break "Remote input interrupted by sleep. Reconnect the controllers."; }
                            let Some(packet) = packet else {
                                lost_left = side == Side::Left;
                                break "Controller notifications ended. Reconnect the controllers.";
                            };
                            if side == Side::Left && packet.value.first() == Some(&0xff) {
                                edges.reset();
                                previous = None;
                                if events.send(InputEvent::LeftUnavailable { disconnected: false }).is_err() { break "Remote input receiver closed."; }
                                continue;
                            }
                            if packet.uuid != notify.uuid || packet.value.first() != Some(&0x23) { continue; }
                            let state = training_core::input::click::decode(&packet.value).ok();
                            let button = InputButton::from_edge(side, edges.receive(state));
                            if (side.released_own_button(previous, state) || (side == Side::Left && button.is_some())) && events.send(InputEvent::SideInput { side }).is_err() {
                                break "Remote input receiver closed.";
                            }
                            previous = state;
                            if let Some(button) = button {
                                let Ok(at) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else { break "The system clock is unavailable."; };
                                if events.send(InputEvent::Button {button, received_at_ms: at.as_millis().to_string()}).is_err() { break "Remote input receiver closed."; }
                            }
                        }
                        event = lifecycle.next() => match event {
                            Some(CentralEvent::DeviceDisconnected(id)) if id == peripheral.id() => {
                                if operation(peripheral.is_connected()).await == Ok(true) { continue; }
                                lost_left = side == Side::Left;
                                break match side {
                                    Side::Left => "Left Click disconnected. Wake both controllers and reconnect.",
                                    Side::Right => "Right Click disconnected. Wake both controllers and reconnect.",
                                };
                            }
                            Some(CentralEvent::DeviceServicesModified(id)) if id == peripheral.id() => { lost_left = side == Side::Left; break "Controller services changed. Reconnect the controllers."; },
                            Some(CentralEvent::StateUpdate(state)) if state != CentralState::PoweredOn => break "Bluetooth is unavailable. Reconnect after restoring Bluetooth.",
                            None => break "Bluetooth lifecycle monitoring ended.", _ => {},
                        },
                        _ = tick.tick() => {},
                    }
                };
                if lost_left {
                    let _ = events.send(InputEvent::LeftUnavailable { disconnected: true });
                } else if live.swap(false, Ordering::SeqCst) {
                    let _ = events.send(InputEvent::Disconnected {
                        message: reason.into(),
                    });
                }
                let _ = disconnect_peripheral(&task_peripheral, &subscriptions).await;
            });
            self.active.get_mut(side.id()).unwrap().task = Some(task);
        }
        Ok(())
    }
}

async fn activate_pod(
    peripheral: &Peripheral,
    subscriptions: &mut Vec<Characteristic>,
) -> Result<
    (
        Characteristic,
        impl futures::Stream<Item = btleplug::api::ValueNotification> + Unpin + use<>,
    ),
    String,
> {
    operation(peripheral.connect())
        .await
        .map_err(|e| e.to_string())?;
    operation(peripheral.discover_services())
        .await
        .map_err(|e| e.to_string())?;
    let characteristics = peripheral.characteristics();
    let firmware = characteristics
        .iter()
        .find(|c| c.service_uuid == uuid_from_u16(0x180a) && c.uuid == uuid_from_u16(0x2a26))
        .ok_or("Controller firmware could not be read.")?;
    let firmware = operation(peripheral.read(firmware))
        .await
        .map_err(|e| e.to_string())?;
    if std::str::from_utf8(&firmware)
        .ok()
        .map(|value| value.trim_matches(char::from(0)).trim())
        != Some("1.1.0")
    {
        return Err(
            "This controller firmware has not been verified. Input remains disabled.".into(),
        );
    }
    let attribute = |uuid| {
        characteristics
            .iter()
            .find(|c| c.service_uuid == uuid_from_u16(0xfc82) && c.uuid.as_u128() == uuid)
    };
    let notify = attribute(CLICK_NOTIFY)
        .filter(|c| c.properties.contains(CharPropFlags::NOTIFY))
        .cloned()
        .ok_or("Controller notifications unavailable.")?;
    let tx = attribute(CLICK_INDICATE)
        .filter(|c| c.properties.contains(CharPropFlags::INDICATE))
        .cloned()
        .ok_or("Controller indications unavailable.")?;
    let rx = attribute(CLICK_RX).ok_or("Controller activation unavailable.")?;
    let write_type =
        activation_write_type(rx.properties).ok_or("Controller activation unavailable.")?;
    let notifications = operation(peripheral.notifications())
        .await
        .map_err(|e| e.to_string())?;
    for characteristic in [notify.clone(), tx] {
        operation(peripheral.subscribe(&characteristic))
            .await
            .map_err(|e| e.to_string())?;
        subscriptions.push(characteristic);
    }
    for bytes in ACTIVATION {
        operation(peripheral.write(rx, bytes, write_type))
            .await
            .map_err(|e| e.to_string())?;
        tokio::time::sleep(ACTIVATION_SPACING).await;
    }
    Ok((notify, notifications))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "ClickSide")]
pub enum Side {
    Left,
    Right,
}
impl Side {
    pub(super) fn from_device_type(device_type: Option<u8>) -> Option<Self> {
        match device_type {
            Some(0x0b) => Some(Self::Left),
            Some(0x0a) => Some(Self::Right),
            _ => None,
        }
    }

    fn released_own_button(self, previous: Option<u16>, current: Option<u16>) -> bool {
        current == Some(0) && InputButton::from_edge(self, previous).is_some()
    }

    fn id(self) -> &'static str {
        match self {
            Self::Left => IDS[0],
            Self::Right => IDS[1],
        }
    }
}
impl InputButton {
    fn from_edge(side: Side, edge: Option<u16>) -> Option<Self> {
        match (side, edge) {
            (Side::Left, Some(1)) => Some(Self::Left),
            (Side::Left, Some(2)) => Some(Self::Up),
            (Side::Left, Some(4)) => Some(Self::Right),
            (Side::Left, Some(8)) => Some(Self::Down),
            (Side::Left, Some(0x100)) => Some(Self::Minus),
            (Side::Right, Some(0x1000)) => Some(Self::Plus),
            (Side::Right, Some(0x10)) => Some(Self::A),
            (Side::Right, Some(0x20)) => Some(Self::B),
            (Side::Right, Some(0x40)) => Some(Self::Y),
            (Side::Right, Some(0x80)) => Some(Self::Z),
            _ => None,
        }
    }
}
pub(super) async fn discover_controllers(
    adapter: &Adapter,
) -> Result<Vec<(Option<u8>, Peripheral)>, BleError> {
    ensure_powered_on(adapter).await?;
    #[cfg(target_os = "android")]
    crate::android::check_location_services()?;
    let mut advertisements = operation(adapter.events()).await?;
    if let Err(error) = operation(adapter.start_scan(ScanFilter::default())).await {
        let _ = operation(adapter.stop_scan()).await;
        return Err(error);
    }
    let observed =
        collect_advertisements(adapter, &mut advertisements, Duration::from_secs(10), false)
            .await?;
    let peripherals = operation(adapter.peripherals()).await?;
    let fresh = peripherals
        .into_iter()
        .filter(|p| observed.contains(&p.id()));
    let advertisements = futures::stream::iter(fresh).then(|peripheral| async move {
        let properties = operation(peripheral.properties()).await?;
        Ok((peripheral, properties))
    });
    manufacturer_controllers(advertisements).await
}

async fn manufacturer_controllers<P>(
    advertisements: impl futures::Stream<
        Item = Result<(P, Option<btleplug::api::PeripheralProperties>), BleError>,
    >,
) -> Result<Vec<(Option<u8>, P)>, BleError> {
    let mut devices = Vec::new();
    let mut advertisements = std::pin::pin!(advertisements);
    while let Some(advertisement) = advertisements.next().await {
        let (peripheral, properties) = advertisement?;
        let Some(properties) = properties else {
            continue;
        };
        if let Some(bytes) = properties.manufacturer_data.get(&0x094a) {
            devices.push((bytes.first().copied(), peripheral));
        }
    }
    Ok(devices)
}

fn select_inputs<P>(
    advertisements: Vec<(Option<u8>, P)>,
    matches: impl Fn(Side, &P) -> bool,
) -> Result<Vec<(Side, P)>, BleError> {
    let mut devices = Vec::new();
    for (device_type, peripheral) in advertisements {
        let Some(side) = Side::from_device_type(device_type) else {
            continue;
        };
        if !matches(side, &peripheral) {
            continue;
        }
        // Keep at most one candidate per side, after filtering its advertisement and identity.
        if devices.iter().any(|(existing, _)| *existing == side) {
            return Err(BleError::Unsupported);
        }
        devices.push((side, peripheral));
    }
    Ok(devices)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn click_remotes_are_found_after_128_unrelated_advertisements() {
        let found = manufacturer_controllers(futures::stream::iter((0..132).map(|index| {
            let mut properties = btleplug::api::PeripheralProperties::default();
            let (manufacturer, bytes) = match index {
                130 => (0x094a, vec![0x42, 0xab]),
                131 => (0x094a, vec![]),
                128 => (0x094a, vec![0x0b]),
                129 => (0x094a, vec![0x0a]),
                _ => (0x1234, vec![0x0b]),
            };
            properties.manufacturer_data.insert(manufacturer, bytes);
            Ok((index, Some(properties)))
        })))
        .await
        .unwrap();
        assert_eq!(
            found,
            [
                (Some(0x0b), 128),
                (Some(0x0a), 129),
                (Some(0x42), 130),
                (None, 131)
            ]
        );
        assert_eq!(
            select_inputs(found, |_, _| true).unwrap(),
            [(Side::Left, 128), (Side::Right, 129)]
        );
    }

    #[test]
    fn discovery_accepts_a_lone_right_pod() {
        let devices = select_inputs(vec![(Some(0x0a), 1)], |_, _| true).unwrap();
        assert_eq!(devices, [(Side::Right, 1)]);
    }

    #[test]
    fn readiness_requires_a_release_of_a_button_owned_by_that_pod() {
        assert!(!Side::Left.released_own_button(Some(0x1000), Some(0)));
        assert!(!Side::Left.released_own_button(None, Some(0)));
        assert!(!Side::Left.released_own_button(Some(0x100), Some(0x100)));
        assert!(Side::Left.released_own_button(Some(0x100), Some(0)));
        assert!(Side::Right.released_own_button(Some(0x1000), Some(0)));
    }

    #[test]
    fn mirrored_letters_and_plus_have_one_authoritative_origin() {
        for (bits, expected) in [
            (0x1000, InputButton::Plus),
            (0x10, InputButton::A),
            (0x20, InputButton::B),
            (0x40, InputButton::Y),
            (0x80, InputButton::Z),
        ] {
            assert_eq!(
                InputButton::from_edge(Side::Right, Some(bits)),
                Some(expected)
            );
            assert_eq!(InputButton::from_edge(Side::Left, Some(bits)), None);
        }
        for (bits, expected) in [
            (1, InputButton::Left),
            (2, InputButton::Up),
            (4, InputButton::Right),
            (8, InputButton::Down),
            (0x100, InputButton::Minus),
        ] {
            assert_eq!(
                InputButton::from_edge(Side::Left, Some(bits)),
                Some(expected)
            );
            assert_eq!(InputButton::from_edge(Side::Right, Some(bits)), None);
        }
        assert_eq!(InputButton::from_edge(Side::Right, Some(0x30)), None);
        assert_eq!(InputButton::from_edge(Side::Right, None), None);
    }
}
