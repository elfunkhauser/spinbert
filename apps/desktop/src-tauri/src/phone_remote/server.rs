use super::{wire::*, *};
use crate::ElapsedClock;
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, Notify, oneshot, watch},
    task::JoinHandle,
    time::Instant,
};
mod connection;

struct Pending {
    id: String,
    command: Option<PhoneCommand>,
    cancel: Option<oneshot::Sender<()>>,
    reply: oneshot::Sender<PhoneResult>,
}
struct ActivePhone {
    _cancel: oneshot::Sender<()>,
    #[cfg(target_os = "macos")]
    _activity: super::network::RemoteActivity,
}
struct State {
    pairing: Pairing,
    settings: PhoneSettings,
    key: Option<Key>,
    code: Option<(Key, Instant)>,
    listener: Option<JoinHandle<()>>,
    laptop_name: Option<String>,
    observed: Option<SystemTime>,
    locked: bool,
    exited: bool,
    active: Option<ActivePhone>,
    generation: u64,
    awake_epoch: Option<u64>,
    peer: u64,
    pending: Option<Pending>,
}
impl State {
    fn expired(&self) -> bool {
        self.observed
            .and_then(|observed| observed.elapsed().ok())
            .is_none_or(|age| age > Duration::from_secs(6))
    }
    fn admits(&self, awake_epoch: Option<u64>) -> bool {
        self.settings.enabled
            && !self.locked
            && !self.expired()
            && awake_epoch.is_some()
            && self.awake_epoch == awake_epoch
    }
    fn observe_lock(&mut self, locked: Option<bool>, epoch: Option<u64>) -> bool {
        let locked_now = locked.unwrap_or(true);
        let changed = self.locked != locked_now
            || self.awake_epoch != epoch
            || (!self.locked && self.expired());
        if changed {
            self.awake_epoch = epoch;
            self.stop();
        }
        self.locked = locked_now;
        let first_observation = self.observed.is_none() && locked.is_some();
        if locked.is_some() {
            // Wall time also advances during suspend on platforms where Instant stops.
            self.observed = Some(SystemTime::now());
        }
        changed || first_observation
    }
    fn disconnect(&mut self) {
        self.active.take();
        self.pending.take();
    }
    fn stop(&mut self) {
        self.expire_code();
        self.disconnect();
        self.generation += 1;
        if let Some(listener) = self.listener.take() {
            listener.abort();
        }
        self.settings.address = None;
        self.clear_code();
    }
    fn clear_code(&mut self) {
        self.settings.qr_svg = None;
        self.code = None;
    }
    fn code_is_expired(&self) -> bool {
        self.code
            .is_some_and(|(_, expires)| Instant::now() >= expires)
    }
    fn expire_code(&mut self) -> bool {
        if !self.code_is_expired() {
            return false;
        }
        self.clear_code();
        self.settings.qr_expired = true;
        true
    }
    fn pairing_secret(&self, enroll: bool) -> Option<Key> {
        match enroll {
            true if self.code_is_expired() => None,
            true => self.code.map(|(key, _)| key),
            false => self.key,
        }
    }
    fn qr(&mut self) -> Result<(), &'static str> {
        let Some(address) = &self.settings.address else {
            return Ok(());
        };
        let code = random().map_err(|_| "Could not create a pairing code.")?;
        let encoded = to_hex(&code);
        let mut url = tauri::Url::parse(&format!(
            "spinbert-remote://{address}?v={VERSION}&code={encoded}"
        ))
        .map_err(|_| "Could not create the pairing QR code.")?;
        if let Some(name) = &self.laptop_name {
            url.query_pairs_mut().append_pair("name", name);
        }
        let qr = qrcode::QrCode::new(url.as_str())
            .map_err(|_| "Could not create the pairing QR code.")?;
        self.settings.qr_svg = Some(qr.render::<qrcode::render::svg::Color>().build());
        self.settings.qr_expired = false;
        self.code = Some((code, Instant::now() + QR_TTL));
        Ok(())
    }
}

pub(crate) struct Server {
    state: Mutex<State>,
    refresh: Notify,
    store: Arc<ActivityStore>,
    path: PathBuf,
    latest: watch::Sender<Option<(ElapsedClock, PhoneStatus)>>,
    notify: Box<dyn Fn() + Send + Sync>,
    dispatch: Box<dyn Fn(PhoneRequest) -> bool + Send + Sync>,
    awake: Box<dyn Fn() -> Option<u64> + Send + Sync>,
    closing: Box<dyn Fn() -> bool + Send + Sync>,
}
// Bounds how long an idle connection can hold one of the two pre-auth handshake slots.
const HELLO_TIMEOUT: Duration = Duration::from_secs(2);
const QR_TTL: Duration = Duration::from_secs(5 * 60);
const STORAGE: &str = "Could not save phone remote settings. Check local storage.";
const DISABLE_STORAGE: &str =
    "Phone remote stopped, but the change could not be saved. Turn it off again to retry.";
impl Server {
    pub(crate) async fn new(
        store: Arc<ActivityStore>,
        directory: PathBuf,
        notify: impl Fn() + Send + Sync + 'static,
        dispatch: impl Fn(PhoneRequest) -> bool + Send + Sync + 'static,
        closing: impl Fn() -> bool + Send + Sync + 'static,
        awake: impl Fn() -> Option<u64> + Send + Sync + 'static,
    ) -> Result<Arc<Self>, &'static str> {
        let pairing = store.phone_pairing().await.map_err(|_| STORAGE)?;
        let path = directory.join("phone-remote-key");
        let key = read_pairing_key(&path, pairing.key_fingerprint)
            .map_err(|_| "Could not read the phone remote key.")?;
        let settings = PhoneSettings {
            enabled: pairing.enabled,
            ..Default::default()
        };
        Ok(Arc::new(Self {
            store,
            path,
            refresh: Notify::new(),
            state: Mutex::new(State {
                pairing,
                settings,
                key,
                code: None,
                listener: None,
                laptop_name: super::network::laptop_name(),
                observed: None,
                locked: true,
                exited: false,
                active: None,
                generation: 0,
                awake_epoch: awake(),
                peer: 0,
                pending: None,
            }),
            latest: watch::channel(None).0,
            notify: Box::new(notify),
            dispatch: Box::new(dispatch),
            closing: Box::new(closing),
            awake: Box::new(awake),
        }))
    }
    pub(crate) async fn settings(&self) -> PhoneSettings {
        let state = self.state.lock().await;
        let mut settings = PhoneSettings {
            enabled: state.pairing.enabled,
            connected: state.active.is_some(),
            lock_state_unavailable: state.observed.is_none(),
            phone: state.key.and(state.pairing.phone.clone()),
            ..state.settings.clone()
        };
        if state.code_is_expired() {
            settings.qr_svg = None;
            settings.qr_expired = true;
        }
        settings
    }
    pub(crate) fn status(&self, status: PhoneStatus) {
        self.latest
            .send_replace(Some((ElapsedClock::now(), status)));
    }
    pub(crate) async fn configure(&self, change: Change) -> Result<(), &'static str> {
        let mut s = self.state.lock().await;
        match change {
            Change::Enable | Change::Disable => {
                let enabled = matches!(change, Change::Enable);
                let mut pairing = s.pairing.clone();
                pairing.enabled = enabled;
                if !enabled {
                    s.stop();
                    s.settings.enabled = false;
                    self.latest.send_replace(None);
                    (self.notify)();
                }
                if self.store.save_phone_pairing(&pairing).await.is_err() {
                    let error = if enabled { STORAGE } else { DISABLE_STORAGE };
                    s.settings.error = Some(error.into());
                    (self.notify)();
                    return Err(error);
                }
                s.pairing = pairing;
                s.settings.enabled = enabled;
                s.settings.error = None;
            }
            Change::Forget => {
                s.disconnect();
                s.key = None;
                s.expire_code();
                s.clear_code();
                (self.notify)();
                forget_pairing(&self.path, &mut s.pairing, STORAGE)?;
                if !s.settings.qr_expired {
                    s.qr()?;
                }
                (self.notify)();
                self.store
                    .save_phone_pairing(&s.pairing)
                    .await
                    .map_err(|_| STORAGE)?;
            }
            Change::Pair => s.qr()?,
        }
        self.refresh.notify_one();
        (self.notify)();
        Ok(())
    }

    pub(crate) async fn closing(&self) {
        if let Some(pending) = self.state.lock().await.pending.take() {
            let _ = pending
                .reply
                .send(PhoneResult::refused("The laptop is closing."));
        }
    }
    pub(crate) async fn exit(&self) {
        let mut s = self.state.lock().await;
        s.exited = true;
        s.stop();
        self.refresh.notify_one();
    }

    pub(crate) async fn monitor(self: Arc<Self>) {
        loop {
            {
                let s = self.state.lock().await;
                if s.exited {
                    return;
                }
                if !s.settings.enabled {
                    drop(s);
                    self.refresh.notified().await;
                    continue;
                }
            }
            let (ip, locked) = tokio::task::spawn_blocking(|| {
                (super::network::wifi_ipv4(), super::network::locked())
            })
            .await
            .unwrap_or((None, None));
            {
                let mut s = self.state.lock().await;
                let lock_changed = s.observe_lock(locked, (self.awake)());
                if lock_changed {
                    self.latest.send_replace(None);
                }
                if lock_changed || s.expire_code() {
                    (self.notify)();
                }
            }
            if locked == Some(false) {
                self.bind(ip).await;
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), self.refresh.notified()).await;
        }
    }
    async fn bind(self: &Arc<Self>, ip: Option<Ipv4Addr>) {
        let mut s = self.state.lock().await;
        if !s.settings.enabled || s.exited {
            return;
        }
        let address = ip
            .filter(|ip| !ip.is_unspecified() && !ip.is_multicast())
            .map(|ip| SocketAddr::from((ip, s.pairing.port)));
        if address.is_some_and(|a| s.settings.address.as_deref() == Some(&a.to_string())) {
            return;
        }
        let previous = s.settings.error.take();
        s.stop();
        let listener = match address {
            Some(a) => TcpListener::bind(a).await.map_err(|e| {
                if e.kind() == io::ErrorKind::AddrInUse {
                    "The phone remote port is in use. Close the other listener and retry."
                } else {
                    "Could not open the phone remote on this Wi-Fi address."
                }
            }),
            None => Err("Connect the laptop to Wi-Fi to use the phone remote."),
        };
        match listener {
            Ok(listener) => {
                s.settings.address = listener.local_addr().ok().map(|addr| addr.to_string());
                if s.key.is_none() && !s.settings.qr_expired {
                    s.settings.error = s.qr().err().map(String::from);
                }
                let host = self.clone();
                let generation = s.generation;
                s.listener = Some(tokio::spawn(host.listen(listener, generation)));
            }
            Err(e) => s.settings.error = Some(e.into()),
        }
        if s.settings.address.is_some() || s.settings.error != previous {
            (self.notify)();
        }
    }

    pub(crate) async fn claim(
        &self,
        id: &str,
    ) -> Result<(PhoneCommand, oneshot::Receiver<()>), &'static str> {
        let mut s = self.state.lock().await;
        if (self.closing)() {
            return Err("The laptop is closing.");
        }
        if !s.admits((self.awake)()) {
            return Err("The laptop session changed. Reconnect the phone.");
        }
        let pending = s
            .pending
            .as_mut()
            .filter(|p| p.id == id && !p.reply.is_closed())
            .ok_or("Phone command expired.")?;
        let command = pending
            .command
            .take()
            .ok_or("Phone command already admitted.")?;
        let (cancel, cancelled) = oneshot::channel();
        pending.cancel = Some(cancel);
        Ok((command, cancelled))
    }
    pub(crate) async fn result(&self, id: &str, result: PhoneResult) {
        let mut s = self.state.lock().await;
        if s.pending.as_ref().is_some_and(|p| p.id == id)
            && let Some(p) = s.pending.take()
        {
            let _ = p.reply.send(result);
        }
    }
}

#[derive(Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "PhoneRemoteChange")]
pub enum Change {
    Enable,
    Disable,
    Forget,
    Pair,
}

#[cfg(test)]
mod tests;
