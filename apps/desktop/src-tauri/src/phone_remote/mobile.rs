//! A connection owns its command queue. Dropping it also drops every unconfirmed reply.
use super::{
    client::{AUTH, Client, LinkEvent, Request, connection_error, monitor, pairing_code},
    *,
};
use crate::{ElapsedClock, runtime::SessionRuntime};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{Emitter, Manager, State};
use tokio::sync::{mpsc, oneshot, watch};

const STORAGE: &str = "Could not access the laptop pairing in local storage.";
const DISCONNECTED: &str = "Connection lost. Check the ride before trying again.";

struct Saved {
    pairing: Pairing,
    key: Option<Key>,
    path: PathBuf,
    store: Arc<ActivityStore>,
}

struct Link {
    view: LaptopState,
    received_at: ElapsedClock,
    commands: Option<mpsc::Sender<Request>>,
    task: Option<tokio::task::JoinHandle<()>>,
    epoch: u64,
}

impl Link {
    fn current_view(&self) -> LaptopState {
        let mut view = self.view.clone();
        if let LaptopState::Remote {
            status: Some(status),
            ..
        } = &mut view
        {
            status.age_ms = status
                .age_after(self.received_at.elapsed())
                .as_millis()
                .min(u128::from(u32::MAX)) as u32;
        }
        view
    }
}

pub(crate) struct Host {
    ready: watch::Sender<Option<Result<Arc<tokio::sync::Mutex<Saved>>, &'static str>>>,
    foreground: watch::Sender<bool>,
    link: Mutex<Link>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            ready: watch::channel(None).0,
            foreground: watch::channel(true).0,
            link: Mutex::new(Link {
                view: LaptopState::Local,
                received_at: ElapsedClock::now(),
                commands: None,
                task: None,
                epoch: 0,
            }),
        }
    }
}

impl Host {
    async fn saved(&self) -> Result<Arc<tokio::sync::Mutex<Saved>>, &'static str> {
        self.ready
            .subscribe()
            .wait_for(Option::is_some)
            .await
            .map_err(|_| STORAGE)?
            .clone()
            .ok_or(STORAGE)?
    }
    fn update(&self, app: &tauri::AppHandle, epoch: u64, event: LinkEvent) {
        let mut link = self.link.lock().unwrap();
        if epoch != link.epoch {
            return;
        }
        let LaptopState::Remote {
            connected,
            status,
            error,
            ..
        } = &mut link.view
        else {
            return;
        };
        match event {
            LinkEvent::Status(commands, latest) => {
                *connected = true;
                *status = Some(latest);
                *error = None;
                link.received_at = ElapsedClock::now();
                link.commands = Some(commands);
            }
            LinkEvent::Offline(reason) => {
                *connected = false;
                *error = reason.map(String::from);
                link.commands = None;
            }
        }
        let _ = app.emit_to("main", "laptop-state", link.current_view());
    }

    fn reset(&self, app: &tauri::AppHandle, saved: &Saved) {
        let mut link = self.link.lock().unwrap();
        link.epoch += 1;
        if let Some(task) = link.task.take() {
            task.abort();
        }
        link.commands = None;
        link.view = if !saved.pairing.enabled {
            LaptopState::Local
        } else if let Some(ip) = &saved.pairing.phone {
            let address = format!("{ip}:{}", saved.pairing.port);
            if let Some(key) = saved.key {
                let app = app.clone();
                let epoch = link.epoch;
                link.task = Some(tokio::spawn(monitor(
                    address,
                    key,
                    self.foreground.subscribe(),
                    move |event| app.state::<Host>().update(&app, epoch, event),
                )))
            }
            LaptopState::Remote {
                laptop: saved
                    .pairing
                    .laptop_name
                    .clone()
                    .unwrap_or_else(|| ip.clone()),
                connected: false,
                status: None,
                error: saved.key.is_none().then(|| AUTH.into()),
            }
        } else {
            LaptopState::Pairing
        };
        let _ = app.emit_to("main", "laptop-state", &link.view);
    }
}

pub(crate) fn foreground(app: &tauri::AppHandle, active: bool) {
    let host = app.state::<Host>();
    host.foreground.send_if_modified(|current| {
        if *current == active {
            return false;
        }
        *current = active;
        true
    });
}

/// Returns a directory under the app data directory that is excluded from backups.
pub(crate) fn private_directory(directory: &Path, ios_name: &str) -> Result<PathBuf, &'static str> {
    // Tauri's Android app_data_dir is Activity.dataDir. Android always excludes no_backup.
    #[cfg(target_os = "android")]
    let private = {
        let _ = ios_name;
        directory.join("no_backup")
    };
    #[cfg(target_os = "ios")]
    let private = directory.join(ios_name);
    std::fs::create_dir_all(&private).map_err(|_| STORAGE)?;
    // Excluding the directory also covers temporary files used during atomic key replacement.
    #[cfg(target_os = "ios")]
    exclude_from_backup(&private, true).map_err(|_| STORAGE)?;
    Ok(private)
}

/// Excludes an existing file or directory from iCloud and device backups.
#[cfg(target_os = "ios")]
pub(crate) fn exclude_from_backup(path: &Path, directory: bool) -> Result<(), ()> {
    use objc2_foundation::{NSNumber, NSString, NSURL, NSURLIsExcludedFromBackupKey};
    let path = NSString::from_str(path.to_str().ok_or(())?);
    let url = NSURL::fileURLWithPath_isDirectory(&path, directory);
    // NSURLIsExcludedFromBackupKey takes an NSNumber boolean.
    unsafe {
        url.setResourceValue_forKey_error(
            Some(&NSNumber::numberWithBool(true)),
            NSURLIsExcludedFromBackupKey,
        )
    }
    .map_err(|_| ())
}

pub(crate) async fn start(app: tauri::AppHandle, runtime: &SessionRuntime, directory: PathBuf) {
    let host = app.state::<Host>();
    let loaded = async {
        let service = runtime.service().map_err(|_| STORAGE)?.ok_or(STORAGE)?;
        let store = service.store.as_ref().ok_or(STORAGE)?.clone();
        let mut pairing = store.phone_pairing().await.map_err(|_| STORAGE)?;
        let path = private_directory(&directory, "LaptopPairing")?.join("laptop-remote-key");
        let key = read_pairing_key(&path, pairing.key_fingerprint).map_err(|_| STORAGE)?;
        if pairing.enabled && !ride_resolved(&service.status()) {
            pairing.enabled = false;
            store
                .save_phone_pairing(&pairing)
                .await
                .map_err(|_| STORAGE)?;
        }
        let saved = Saved {
            pairing,
            key,
            path,
            store,
        };
        runtime.block_local_bluetooth(saved.pairing.enabled);
        host.reset(&app, &saved);
        Ok(Arc::new(tokio::sync::Mutex::new(saved)))
    }
    .await;
    host.ready.send_replace(Some(loaded));
}

fn ride_resolved(status: &crate::recording_service::RecordingStatus) -> bool {
    matches!(status.state.as_str(), "idle" | "completed" | "interrupted")
        && status.pending_fragments == 0
        && status.pending_events == 0
}

#[tauri::command]
pub(crate) async fn laptop_state(host: State<'_, Host>) -> Result<LaptopState, &'static str> {
    host.saved().await?;
    Ok(host.link.lock().unwrap().current_view())
}

#[tauri::command]
pub(crate) async fn laptop_mode(
    app: tauri::AppHandle,
    host: State<'_, Host>,
    runtime: State<'_, Arc<SessionRuntime>>,
    mode: LaptopMode,
) -> Result<(), &'static str> {
    let saved = match host.saved().await {
        Ok(saved) => saved,
        Err(_) if matches!(mode, LaptopMode::Leave) => {
            // Storage failed before any connection started. The rider explicitly chose
            // local training for this launch, so no saved preference needs to change.
            runtime.block_local_bluetooth(false);
            app.emit_to("main", "laptop-state", LaptopState::Local)
                .map_err(|_| STORAGE)?;
            return Ok(());
        }
        Err(reason) => return Err(reason),
    };
    let mut saved = saved.lock().await;
    let mut pairing = saved.pairing.clone();
    pairing.enabled = matches!(mode, LaptopMode::Enter);
    let _admission;
    if pairing.enabled {
        _admission = runtime
            .admit_local_ride()
            .await
            .map_err(|_| "Remote mode is already active.")?;
        let service = runtime.service().map_err(|_| STORAGE)?.ok_or(STORAGE)?;
        if !ride_resolved(&service.status()) {
            return Err("Finish saving or discard the ride on this phone first.");
        }
        runtime.block_local_bluetooth(true);
        if runtime.disconnect().await.is_err() {
            runtime.block_local_bluetooth(false);
            return Err(
                "Could not disconnect this phone’s equipment. Check it on the Ride screen.",
            );
        }
    }
    if matches!(mode, LaptopMode::Forget) {
        saved.key = None;
        host.reset(&app, &saved);
        forget_pairing(&saved.path, &mut pairing, STORAGE).map_err(|_| STORAGE)?;
    }
    if saved.store.save_phone_pairing(&pairing).await.is_err() {
        runtime.block_local_bluetooth(saved.pairing.enabled);
        return Err(STORAGE);
    }
    runtime.block_local_bluetooth(pairing.enabled);
    saved.pairing = pairing;
    host.reset(&app, &saved);
    Ok(())
}

#[tauri::command]
pub(crate) async fn pair_laptop(
    app: tauri::AppHandle,
    host: State<'_, Host>,
    code: String,
) -> Result<(), &'static str> {
    let pairing_code = pairing_code(&code)?;
    let saved = host.saved().await?;
    let mut saved = saved.lock().await;
    if !saved.pairing.enabled {
        return Err("Open Control a laptop first.");
    }
    let client = Client::login(&pairing_code.address.to_string(), &pairing_code.key, true)
        .await
        .map_err(connection_error)?;
    let key = client.paired;
    let mut pairing = saved.pairing.clone();
    pairing.port = pairing_code.address.port();
    pairing.phone = Some(pairing_code.address.ip().to_string());
    pairing.laptop_name = pairing_code.name;
    let pruned = commit_pairing(
        &saved.store,
        &saved.path,
        saved.key,
        key,
        &mut pairing,
        STORAGE,
    )
    .await?;
    saved.pairing = pairing;
    saved.key = Some(key);
    host.reset(&app, &saved);
    pruned.then_some(()).ok_or(STORAGE)
}

#[tauri::command]
pub(crate) async fn laptop_command(
    host: State<'_, Host>,
    command: PhoneCommand,
) -> Result<PhoneResult, &'static str> {
    let (reply, answer) = oneshot::channel();
    {
        let link = host.link.lock().unwrap();
        // shortcut: Transit delay is not counted, so a frame stuck in a TCP backlog can
        // look fresh for up to 3 s. Native seenRide/seenTarget/seenInterval checks bound
        // the effect. Upgrade to handshake RTT if real use shows this is a problem.
        if !*host.foreground.borrow()
            || !matches!(&link.view, LaptopState::Remote { connected: true, status: Some(s), .. }
                if s.age_after(link.received_at.elapsed()) <= STATUS_MAX_AGE)
        {
            return Err("Wait for current laptop status.");
        }
        link.commands
            .as_ref()
            .ok_or(DISCONNECTED)?
            .try_send(Request { command, reply })
            .map_err(|_| "The laptop is busy. Check the ride before retrying.")?;
    }
    tokio::time::timeout(Duration::from_secs(12), answer)
        .await
        .map_err(|_| DISCONNECTED)?
        .map_err(|_| DISCONNECTED)
}
