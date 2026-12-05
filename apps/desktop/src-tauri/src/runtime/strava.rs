use super::SessionRuntime;
use crate::dto::{AppError, ErrorCode};
use reqwest::{Client, Method, RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri_plugin_opener::OpenerExt;
#[cfg(any(desktop, test))]
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};
use tokio::{sync::Mutex as AsyncMutex, time::timeout};
use training_desktop::recording_service::RecordingStatus;
use ts_rs::TS;

const REQUEST_FAILED: &str = "The Strava service is unavailable or the request was declined.";

#[derive(Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StravaStatus {
    configured: bool,
    reachable: bool,
    connected: bool,
    automatic: bool,
    uploads_available: bool,
    pending: usize,
    message: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    connected: bool,
    automatic: bool,
    uploads_available: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Authorization {
    authorization_url: String,
}

#[derive(Deserialize)]
struct Registration {
    token: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Upload {
    NotUploaded,
    Processing,
    Uploaded,
    Rejected,
    Uncertain,
}

struct ServiceClient {
    base: Url,
    token_path: PathBuf,
    /// Backed-up location of tokens saved before they moved to the private directory.
    legacy_token_path: Option<PathBuf>,
    http: Client,
}

pub struct StravaSync {
    service_client: Option<Result<ServiceClient, AppError>>,
    directory: PathBuf,
    queue_lock: Mutex<()>,
    installation_token_override: AsyncMutex<Option<String>>,
    #[cfg(any(mobile, test))]
    confirmations: tokio::sync::broadcast::Sender<String>,
    connect_listener: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    message: Mutex<Option<String>>,
}

fn error(message: &str) -> AppError {
    AppError::new(ErrorCode::Integration, message)
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, b)| {
            if [8, 13, 18, 23].contains(&index) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
            }
        })
}

fn valid_token(token: &str) -> bool {
    token.len() >= 43
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

enum ConfirmationSource {
    #[cfg(any(desktop, test))]
    Loopback(TcpListener),
    #[cfg(any(mobile, test))]
    Mobile(tokio::sync::broadcast::Receiver<String>),
}

#[cfg(any(mobile, test))]
fn mobile_confirmation(url: &Url) -> Option<&str> {
    let token = url
        .as_str()
        .strip_prefix("spinbert://strava/complete?confirm=")?;
    (token.len() == 43 && valid_token(token)).then_some(token)
}

impl ServiceClient {
    fn configured(directory: &Path, origin: &str) -> Result<Self, AppError> {
        let base = Url::parse(origin).map_err(|_| error("Invalid Strava service URL."))?;
        if base.scheme() != "https"
            || !base.username().is_empty()
            || base.password().is_some()
            || base.path() != "/"
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(error("Invalid Strava service URL."));
        }
        let http = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| error(REQUEST_FAILED))?;
        #[cfg(desktop)]
        let (token_path, legacy_token_path) = (directory.join("installation-token"), None);
        // Mobile keeps the token out of cloud backups and device transfers.
        #[cfg(mobile)]
        let (token_path, legacy_token_path) = {
            let private = directory
                .parent()
                .and_then(|root| {
                    crate::phone_remote::mobile::private_directory(root, "StravaSync").ok()
                })
                .ok_or_else(|| error("Could not access the Strava installation token."))?;
            (
                private.join("strava-installation-token"),
                Some(directory.join("installation-token")),
            )
        };
        Ok(Self {
            base,
            token_path,
            legacy_token_path,
            http,
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let mut url = self.base.clone();
        url.set_path(path);
        self.http.request(method, url)
    }

    fn token(&self, token_override: Option<&str>) -> Result<Option<String>, AppError> {
        if let Some(token) = token_override {
            return if valid_token(token) {
                Ok(Some(token.into()))
            } else {
                Err(error("Invalid Strava installation token."))
            };
        }
        // Same filesystem, so the move is atomic; NotFound means it already moved or never existed.
        if let Some(legacy) = &self.legacy_token_path
            && let Err(cause) = fs::rename(legacy, &self.token_path)
            && cause.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error("Could not read the Strava installation token."));
        }
        match fs::read_to_string(&self.token_path) {
            Ok(token) => Ok(valid_token(&token).then_some(token)),
            Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(error("Could not read the Strava installation token.")),
        }
    }

    fn save_token(&self, token: &str) -> Result<(), AppError> {
        if !valid_token(token) {
            return Err(error("Invalid Strava installation token."));
        }
        let directory = self
            .token_path
            .parent()
            .ok_or_else(|| error("Could not save the Strava installation token."))?;
        let save_error = |_| error("Could not save the Strava installation token.");
        fs::create_dir_all(directory).map_err(save_error)?;
        training_desktop::file_export::write_atomic_with(&self.token_path, |file| {
            file.write_all(token.as_bytes())
        })
        .map_err(|_| error("Could not save the Strava installation token."))
    }

    async fn register(&self) -> Result<String, AppError> {
        let response = self
            .request(Method::POST, "/strava/installations")
            .send()
            .await
            .map_err(|_| error(REQUEST_FAILED))?;
        if response.status() != StatusCode::CREATED {
            return Err(error(REQUEST_FAILED));
        }
        let Registration { token } = response
            .json()
            .await
            .map_err(|_| error("Invalid Strava installation token."))?;
        self.save_token(&token)?;
        Ok(token)
    }

    async fn send(
        &self,
        token_override: &mut Option<String>,
        request: RequestBuilder,
    ) -> Result<reqwest::Response, AppError> {
        let token = match self.token(token_override.as_deref())? {
            Some(token) => token,
            None => self.register().await?,
        };
        let response = request
            .try_clone()
            .ok_or_else(|| error(REQUEST_FAILED))?
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| error(REQUEST_FAILED))?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let body: serde_json::Value = response.json().await.map_err(|_| error(REQUEST_FAILED))?;
        if body != serde_json::json!({"error": "Unauthorized."}) {
            return Err(error(REQUEST_FAILED));
        }
        if let Err(cause) = fs::remove_file(&self.token_path)
            && cause.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error(
                "Could not remove the rejected Strava installation token.",
            ));
        }
        *token_override = None;
        request
            .bearer_auth(self.register().await?)
            .send()
            .await
            .map_err(|_| error(REQUEST_FAILED))
    }

    async fn send_checked(
        &self,
        token_override: &mut Option<String>,
        request: RequestBuilder,
    ) -> Result<reqwest::Response, AppError> {
        self.send(token_override, request)
            .await?
            .error_for_status()
            .map_err(|_| error(REQUEST_FAILED))
    }
}

impl StravaSync {
    pub fn start(directory: PathBuf, runtime: Arc<SessionRuntime>, simulated: bool) -> Arc<Self> {
        // Runtime overrides are development-only. Tauri forwards its prefixed
        // variable through the native mobile build tools.
        let override_url = cfg!(debug_assertions)
            .then(|| std::env::var("SPINBERT_STRAVA_URL").ok())
            .flatten();
        let origin = override_url
            .as_deref()
            .or(option_env!("SPINBERT_STRAVA_URL"))
            .or(option_env!("TAURI_SPINBERT_STRAVA_URL"));
        let sync = Arc::new(Self::new(directory, origin, simulated));
        if matches!(&sync.service_client, Some(Ok(_))) {
            let worker = Arc::clone(&sync);
            tauri::async_runtime::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(15));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tick.tick().await;
                    worker.drain(&runtime).await;
                }
            });
        }
        sync
    }

    fn new(directory: PathBuf, origin: Option<&str>, simulated: bool) -> Self {
        let directory = directory.join("strava-sync");
        Self {
            service_client: origin
                .filter(|_| !simulated)
                .map(|origin| ServiceClient::configured(&directory, origin)),
            directory,
            queue_lock: Mutex::new(()),
            installation_token_override: AsyncMutex::new(
                cfg!(debug_assertions)
                    .then(|| std::env::var("SPINBERT_STRAVA_INSTALLATION_TOKEN").ok())
                    .flatten(),
            ),
            #[cfg(any(mobile, test))]
            confirmations: tokio::sync::broadcast::channel(8).0,
            connect_listener: Mutex::new(None),
            message: Mutex::new(if simulated {
                Some("Strava is not available in simulator mode.".into())
            } else if origin.is_none() {
                Some("This build has no Strava service configured.".into())
            } else {
                None
            }),
        }
    }

    fn service_client(&self) -> Result<&ServiceClient, AppError> {
        self.service_client
            .as_ref()
            .ok_or_else(|| error("The Strava service is not configured."))?
            .as_ref()
            .map_err(Clone::clone)
    }

    #[cfg(mobile)]
    pub(crate) fn listen_for_confirmation(self: &Arc<Self>, app: &tauri::AppHandle) {
        use tauri_plugin_deep_link::DeepLinkExt;
        if self.service_client().is_err() {
            return;
        }
        let worker = self.clone();
        app.deep_link().on_open_url(move |event| {
            for url in event.urls() {
                worker.handle_mobile_link(&url);
            }
        });
        let worker = self.clone();
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Ok(Some(urls)) = app.deep_link().get_current() {
                for url in urls {
                    worker.handle_mobile_link(&url);
                }
            }
        });
    }

    #[cfg(mobile)]
    fn handle_mobile_link(self: &Arc<Self>, url: &Url) {
        let Some(confirm) = mobile_confirmation(url) else {
            return;
        };
        // A cold launch has no browser listener, but the installation token is already on disk.
        if let Err(undelivered) = self.confirmations.send(confirm.to_owned()) {
            let worker = self.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(cause) = worker.confirm_connection(&undelivered.0).await {
                    worker.note(&cause.message);
                }
            });
        }
    }

    async fn confirm_connection(&self, confirm: &str) -> Result<bool, AppError> {
        let client = self.service_client()?;
        let token_override = self.installation_token_override.lock().await;
        let Some(token) = client.token(token_override.as_deref())? else {
            return Ok(false);
        };
        let response = client
            .request(Method::POST, "/strava/confirm")
            .bearer_auth(token)
            .json(&serde_json::json!({ "confirm": confirm }))
            .send()
            .await
            .map_err(|_| error(REQUEST_FAILED))?;
        match response.status() {
            StatusCode::OK => {
                // A newly authorized link starts with uploads on unless the rider opted out.
                if self.local_automatic() != Some(false) {
                    self.set_local(Some(true))
                        .map_err(|_| error("Could not save the local Strava preference."))?;
                }
                self.clear_message();
                Ok(true)
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::GONE => Ok(false),
            _ => Err(error(REQUEST_FAILED)),
        }
    }

    async fn complete_connection(&self, mut source: ConfirmationSource) -> Result<(), AppError> {
        loop {
            let confirm = match &mut source {
                #[cfg(any(desktop, test))]
                ConfirmationSource::Loopback(listener) => {
                    let (stream, _) = listener
                        .accept()
                        .await
                        .map_err(|_| error("Could not accept Strava sign-in."))?;
                    let Ok(Ok(Some(confirm))) =
                        timeout(Duration::from_secs(5), serve_confirmation(stream)).await
                    else {
                        continue;
                    };
                    confirm
                }
                #[cfg(any(mobile, test))]
                ConfirmationSource::Mobile(receiver) => match receiver.recv().await {
                    Ok(confirm) => confirm,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => return Err(error("The Strava sign-in listener closed.")),
                },
            };
            if self.confirm_connection(&confirm).await? {
                return Ok(());
            }
        }
    }

    // Older versions used an empty file for enabled and removed it on opt-out.
    // Keep an explicit "off" across new connections as well as status refreshes.
    fn local_automatic(&self) -> Option<bool> {
        match fs::metadata(self.directory.join("automatic")) {
            Ok(marker) => Some(marker.is_file() && marker.len() == 0),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => Some(false),
        }
    }

    fn enabled(&self) -> bool {
        self.local_automatic() == Some(true)
    }

    fn reconcile_automatic(&self, connection: Option<&Connection>) -> bool {
        let enabled = self.enabled();
        if enabled && connection.is_some_and(|c| !c.connected || !c.automatic) {
            if self.set_local(None).is_err() {
                self.note("Could not clear the local Strava queue.");
            }
            return false;
        }
        enabled
    }

    fn pending(&self) -> Vec<String> {
        fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                entry
                    .file_name()
                    .into_string()
                    .ok()
                    .filter(|id| valid_id(id))
            })
            .collect()
    }

    fn set_local(&self, preference: Option<bool>) -> std::io::Result<()> {
        let _queue = self
            .queue_lock
            .lock()
            .map_err(|_| std::io::Error::other("Strava queue lock failed"))?;
        let marker = self.directory.join("automatic");
        if let Some(enabled) = preference {
            fs::create_dir_all(&self.directory)?;
            crate::file_export::write_atomic_with(&marker, |file| {
                file.write_all(if enabled { b"" } else { b"off" })
            })
            .map_err(|_| std::io::Error::other("Could not save the local Strava preference."))?;
        } else if self.local_automatic() != Some(false)
            && let Err(cause) = fs::remove_file(marker)
            && cause.kind() != std::io::ErrorKind::NotFound
        {
            return Err(cause);
        }
        if preference != Some(true) {
            for id in self.pending() {
                fs::remove_file(self.directory.join(id))?;
            }
        }
        Ok(())
    }

    pub fn enqueue(&self, status: &RecordingStatus) {
        let Some(id) = status.activity_id.as_deref().filter(|id| valid_id(id)) else {
            return;
        };
        if !matches!(&self.service_client, Some(Ok(_)))
            || status.state != "completed"
            || status.error.is_some()
        {
            return;
        }
        if let Ok(_queue) = self.queue_lock.lock()
            && self.enabled()
            && fs::File::create(self.directory.join(id))
                .and_then(|file| file.sync_all())
                .is_err()
        {
            self.note("The ride is saved, but it could not be queued for Strava.");
        }
    }

    fn note(&self, message: &str) {
        if let Ok(mut note) = self.message.lock() {
            *note = Some(message.into());
        }
    }

    fn clear_message(&self) {
        if let Ok(mut message) = self.message.lock() {
            *message = None;
        }
    }

    async fn drain(&self, runtime: &SessionRuntime) {
        let Ok(client) = self.service_client() else {
            return;
        };
        let mut token_override = self.installation_token_override.lock().await;
        if !self.enabled() {
            return;
        }
        let Some(id) = self.pending().into_iter().next() else {
            return;
        };
        let file = self.directory.join(&id);
        let path = format!("/strava/rides/{id}");
        let response = client
            .send(&mut token_override, client.request(Method::GET, &path))
            .await;
        match response {
            Ok(response) if response.status().is_success() => match response.json::<Upload>().await
            {
                Ok(Upload::NotUploaded) => {}
                Ok(upload) => {
                    self.finish_upload(file, upload);
                    return;
                }
                Err(_) => {
                    self.note("Strava's response could not be checked. The ride stays queued.");
                    return;
                }
            },
            response => {
                self.upload_error(response, file);
                return;
            }
        }
        let store = runtime.store().ok().flatten();
        let Some(store) = store else { return };
        let bytes = match store.export_fit(id.clone()).await {
            Ok(fit) => fit.bytes,
            Err(
                training_desktop::storage::StoreError::InvalidData
                | training_desktop::storage::StoreError::Corrupt
                | training_desktop::storage::StoreError::Export(_),
            ) => {
                // If deletion fails, the ride stays queued for another export attempt.
                let _ = fs::remove_file(file);
                self.note("A queued ride could not be exported to Strava.");
                return;
            }
            Err(_) => return,
        };
        let response = client
            .send(
                &mut token_override,
                client
                    .request(Method::POST, &path)
                    .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                    .body(bytes),
            )
            .await;
        match response {
            Ok(response) if response.status().is_success() => {
                if let Ok(result) = response.json::<Upload>().await {
                    self.finish_upload(file, result);
                }
            }
            response => self.upload_error(response, file),
        }
    }

    fn upload_error(&self, response: Result<reqwest::Response, AppError>, file: PathBuf) {
        match response {
            Ok(response) if response.status() == StatusCode::CONFLICT => {
                if self.set_local(None).is_err() {
                    self.note("Could not clear the local Strava queue.");
                } else {
                    self.note(
                        "Strava is disconnected or automatic uploads are off. Check Settings.",
                    );
                }
            }
            Ok(response) if response.status() == StatusCode::TOO_MANY_REQUESTS => {
                self.note("Strava's rate limit was reached. The ride stays queued.")
            }
            Ok(response) if response.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                // If deletion fails, the ride stays queued and may be retried.
                let _ = fs::remove_file(file);
                self.note("The saved FIT file is too large for the Strava upload service.");
            }
            _ => self.note("Strava is unavailable. The ride stays queued."),
        }
    }

    fn finish_upload(&self, file: PathBuf, upload: Upload) {
        let message = match upload {
            Upload::NotUploaded => return,
            Upload::Processing => {
                self.note("Strava is processing your ride.");
                return;
            }
            Upload::Uploaded => "Ride uploaded to Strava.",
            Upload::Rejected => "Strava rejected the ride. Check your Strava account.",
            Upload::Uncertain => {
                "Strava could not confirm this upload. Check your Strava account before uploading it again."
            }
        };
        // If deletion fails, the worker checks the upload journal again.
        let _ = fs::remove_file(file);
        self.note(message);
    }
}

#[cfg(any(desktop, test))]
async fn serve_confirmation(mut stream: TcpStream) -> std::io::Result<Option<String>> {
    let mut headers = BufReader::new(&mut stream).take(8 * 1024);
    let mut request_line = Vec::new();
    headers.read_until(b'\n', &mut request_line).await?;
    let mut line = Vec::new();
    while line != b"\r\n" {
        line.clear();
        if headers.read_until(b'\n', &mut line).await? == 0 {
            return Ok(None);
        }
    }
    let confirm = std::str::from_utf8(&request_line)
        .ok()
        .and_then(|line| line.strip_suffix("\r\n"))
        .and_then(|line| line.strip_prefix("GET /strava/complete?confirm="))
        .and_then(|line| line.split_once(' '))
        .filter(|(token, version)| {
            token.len() == 43 && valid_token(token) && matches!(*version, "HTTP/1.1" | "HTTP/1.0")
        })
        .map(|(token, _)| token.to_owned());

    let reply = if confirm.is_some() {
        let body = include_str!("strava-complete.html");
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    } else {
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
    };
    stream.write_all(reply.as_bytes()).await?;
    Ok(confirm)
}

#[tauri::command]
pub async fn strava_status(
    sync: tauri::State<'_, Arc<StravaSync>>,
) -> Result<StravaStatus, AppError> {
    if sync.service_client.is_none() {
        return Ok(StravaStatus {
            message: sync.message.lock().ok().and_then(|message| message.clone()),
            ..Default::default()
        });
    }
    let mut token_override = sync.installation_token_override.lock().await;
    let connection = match sync.service_client() {
        Ok(client) => match client
            .send_checked(&mut token_override, client.request(Method::GET, "/strava"))
            .await
        {
            Ok(response) => response.json::<Connection>().await.ok(),
            Err(_) => None,
        },
        Err(_) => None,
    };
    let automatic = sync.reconcile_automatic(connection.as_ref());
    Ok(StravaStatus {
        configured: true,
        reachable: connection.is_some(),
        connected: connection.as_ref().is_some_and(|value| value.connected),
        automatic,
        uploads_available: connection.is_some_and(|value| value.uploads_available),
        pending: sync.pending().len(),
        message: sync.message.lock().ok().and_then(|message| message.clone()),
    })
}

pub(crate) fn authorization_url(value: &str) -> Result<Url, AppError> {
    let url = Url::parse(value).map_err(|_| error("Invalid Strava sign-in link."))?;
    if !is_strava_authorization_url(&url) {
        return Err(error("Invalid Strava sign-in link."));
    }
    Ok(url)
}

fn is_strava_authorization_url(url: &Url) -> bool {
    url.origin().ascii_serialization() == "https://www.strava.com"
        && url.path() == "/oauth/authorize"
        && url.username().is_empty()
        && url.password().is_none()
}

#[cfg(any(mobile, test))]
fn mobile_authorization_urls(url: &Url) -> Option<(String, String)> {
    if !is_strava_authorization_url(url) {
        return None;
    }
    let query = url.query()?;
    // Strava's mobile OAuth endpoints share the same query: https://developers.strava.com/docs/authentication/#mobile-applications
    Some((
        format!("strava://oauth/mobile/authorize?{query}"),
        format!("https://www.strava.com/oauth/mobile/authorize?{query}"),
    ))
}

async fn open_authorization(
    app: &tauri::AppHandle,
    url: &Url,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(desktop)]
    if std::env::var_os("SPINBERT_STRAVA_INSTALLATION_TOKEN").is_some() {
        // The opener may spawn a browser. Strip the development credential before invoking it.
        let status = std::process::Command::new(std::env::current_exe()?)
            .env_remove("SPINBERT_STRAVA_INSTALLATION_TOKEN")
            .args(["--open-strava-sign-in", url.as_str()])
            .status()?;
        return if status.success() {
            Ok(())
        } else {
            Err("Browser launch failed.".into())
        };
    }
    let opener = app.opener();
    #[cfg(mobile)]
    if let Some((app_url, web_url)) = mobile_authorization_urls(url) {
        #[cfg(target_os = "android")]
        let can_open_app = true;
        #[cfg(target_os = "ios")]
        let can_open_app = {
            use objc2::MainThreadMarker;
            use objc2_foundation::{NSString, NSURL};
            use objc2_ui_kit::UIApplication;

            let url = app_url.clone();
            let (send, receive) = tokio::sync::oneshot::channel();
            app.run_on_main_thread(move || {
                let can_open = MainThreadMarker::new().is_some_and(|main| {
                    NSURL::URLWithString(&NSString::from_str(&url))
                        .is_some_and(|url| UIApplication::sharedApplication(main).canOpenURL(&url))
                });
                let _ = send.send(can_open);
            })?;
            receive.await?
        };
        if can_open_app && opener.open_url(app_url, None::<&str>).is_ok() {
            return Ok(());
        }
        return Ok(opener.open_url(web_url, None::<&str>)?);
    }
    Ok(opener.open_url(url.as_str(), None::<&str>)?)
}

#[tauri::command]
pub async fn connect_strava(
    app: tauri::AppHandle,
    sync: tauri::State<'_, Arc<StravaSync>>,
) -> Result<(), AppError> {
    let client = sync.service_client()?;
    let mut token_override = sync.installation_token_override.lock().await;
    let listener_task = || {
        sync.connect_listener
            .lock()
            .map_err(|_| error("Could not manage the Strava sign-in listener."))
    };
    let previous = listener_task()?.take();
    if let Some(task) = previous {
        task.abort();
        let _ = task.await;
    }
    #[cfg(desktop)]
    let (source, body) = {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| error("Could not listen for Strava sign-in."))?;
        let port = listener
            .local_addr()
            .map_err(|_| error("Could not read the Strava sign-in port."))?
            .port();
        (
            ConfirmationSource::Loopback(listener),
            serde_json::json!({ "port": port }),
        )
    };
    #[cfg(mobile)]
    let (source, body) = (
        ConfirmationSource::Mobile(sync.confirmations.subscribe()),
        serde_json::json!({ "mobile": true }),
    );
    sync.set_local(None)
        .map_err(|_| error("Could not clear the local Strava queue."))?;
    let request = client.request(Method::POST, "/strava/connect").json(&body);
    let authorization = client
        .send_checked(&mut token_override, request)
        .await?
        .json::<Authorization>()
        .await
        .map_err(|_| error("The Strava sign-in link could not be read."))?;
    let url = authorization_url(&authorization.authorization_url)?;
    open_authorization(&app, &url)
        .await
        .map_err(|_| error("Could not open the browser for Strava sign-in."))?;
    let worker = Arc::clone(sync.inner());
    *listener_task()? = Some(tauri::async_runtime::spawn(async move {
        match timeout(
            Duration::from_secs(5 * 60),
            worker.complete_connection(source),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(cause)) => worker.note(&cause.message),
            Err(_) => worker.note("Strava sign-in timed out. Try connecting again."),
        }
    }));
    Ok(())
}

#[tauri::command]
pub async fn set_strava_automatic(
    sync: tauri::State<'_, Arc<StravaSync>>,
    enabled: bool,
) -> Result<(), AppError> {
    let mut token_override = sync.installation_token_override.lock().await;
    if !enabled || !sync.enabled() {
        sync.set_local(Some(false))
            .map_err(|_| error("Could not clear the local Strava queue."))?;
    }
    let client = sync.service_client()?;
    let request = client
        .request(Method::PUT, "/strava/automatic")
        .json(&serde_json::json!({ "enabled": enabled }));
    client.send_checked(&mut token_override, request).await?;
    if enabled {
        sync.set_local(Some(true))
            .map_err(|_| error("Could not save the local Strava preference."))?;
    }
    sync.clear_message();
    Ok(())
}

#[tauri::command]
pub async fn disconnect_strava(sync: tauri::State<'_, Arc<StravaSync>>) -> Result<(), AppError> {
    let client = sync.service_client()?;
    let mut token_override = sync.installation_token_override.lock().await;
    sync.set_local(Some(false))
        .map_err(|_| error("Could not clear the local Strava queue."))?;
    let request = client.request(Method::DELETE, "/strava");
    client.send_checked(&mut token_override, request).await?;
    sync.clear_message();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unconfigured_build_and_simulator_report_unavailable_without_a_client() {
        use tauri::Manager;
        for (origin, simulated, message) in [
            (None, false, "This build has no Strava service configured."),
            (
                Some("https://spinbert.example"),
                true,
                "Strava is not available in simulator mode.",
            ),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let sync = Arc::new(StravaSync::new(directory.path().into(), origin, simulated));
            assert!(sync.service_client.is_none());
            let app = tauri::test::mock_builder()
                .manage(sync)
                .build(tauri::test::mock_context(tauri::test::noop_assets()))
                .unwrap();
            let status = strava_status(app.state()).await.unwrap();
            assert!(!status.configured && !status.reachable && !status.connected);
            assert_eq!(status.message.as_deref(), Some(message));
            assert_eq!(status.pending, 0);
            assert!(!directory.path().join("strava-sync").exists());
        }
    }

    fn service_client(directory: &Path) -> ServiceClient {
        ServiceClient {
            base: Url::parse("https://spinbert.example").unwrap(),
            token_path: directory.join("installation-token"),
            legacy_token_path: None,
            http: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap(),
        }
    }

    fn sync(directory: &Path, client: ServiceClient) -> StravaSync {
        StravaSync {
            service_client: Some(Ok(client)),
            directory: directory.into(),
            queue_lock: Mutex::new(()),
            installation_token_override: AsyncMutex::new(None),
            #[cfg(any(mobile, test))]
            confirmations: tokio::sync::broadcast::channel(8).0,
            connect_listener: Mutex::new(None),
            message: Mutex::new(None),
        }
    }

    async fn serve_once(
        listener: &TcpListener,
        request: &str,
        status: &str,
        response: &str,
    ) -> (Option<String>, Vec<u8>) {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line, format!("{request} HTTP/1.1\r\n"));
        let mut content_length = 0;
        let mut authorization = None;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            let Some((name, value)) = line.trim_end().split_once(':') else {
                assert_eq!(line, "\r\n");
                break;
            };
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().unwrap();
            }
            if name.eq_ignore_ascii_case("authorization") {
                authorization = Some(value.trim().to_owned());
            }
        }
        let mut body = vec![0; content_length];
        reader.read_exact(&mut body).await.unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len(),
        );
        stream.write_all(response.as_bytes()).await.unwrap();
        (authorization, body)
    }

    #[test]
    fn installation_token_is_validated_saved_privately_and_overridden_by_environment() {
        let directory = tempfile::tempdir().unwrap();
        let client = service_client(&directory.path().join("strava-sync"));
        assert_eq!(client.token(None).unwrap(), None);

        let stored = "a".repeat(43);
        client.save_token(&stored).unwrap();
        assert_eq!(
            client.token(None).unwrap().as_deref(),
            Some(stored.as_str())
        );
        assert!(client.save_token("invalid").is_err());
        assert_eq!(
            client.token(None).unwrap().as_deref(),
            Some(stored.as_str())
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&client.token_path)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let overridden = "b".repeat(43);
        assert_eq!(
            client.token(Some(&overridden)).unwrap().as_deref(),
            Some(overridden.as_str())
        );
        assert!(client.token(Some("invalid")).is_err());
        fs::write(&client.token_path, "invalid").unwrap();
        assert_eq!(client.token(None).unwrap(), None);
    }

    #[test]
    fn legacy_installation_token_moves_to_the_private_path_once() {
        let directory = tempfile::tempdir().unwrap();
        let private = directory.path().join("private");
        fs::create_dir(&private).unwrap();
        let legacy = directory.path().join("installation-token");
        let client = ServiceClient {
            legacy_token_path: Some(legacy.clone()),
            ..service_client(&private)
        };
        assert_eq!(client.token(None).unwrap(), None);

        let stored = "a".repeat(43);
        fs::write(&legacy, &stored).unwrap();
        assert_eq!(
            client.token(None).unwrap().as_deref(),
            Some(stored.as_str())
        );
        assert!(!legacy.exists());
        assert_eq!(
            client.token(None).unwrap().as_deref(),
            Some(stored.as_str())
        );
    }

    #[tokio::test]
    async fn only_the_service_unauthorized_response_replaces_the_installation_token() {
        for rejected_installation in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut client = service_client(directory.path());
            client.base =
                Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
            let stored = "a".repeat(43);
            let replacement = "b".repeat(43);
            client.save_token(&stored).unwrap();
            let mut token_override = Some("c".repeat(43));
            let body = if rejected_installation {
                r#"{"error":"Unauthorized."}"#
            } else {
                r#"{"error":"Proxy denied the request."}"#
            };
            let mut responses = vec![("GET /strava", "401 Unauthorized", body.into())];
            if rejected_installation {
                responses.extend([
                    (
                        "POST /strava/installations",
                        "201 Created",
                        serde_json::json!({"token": replacement}).to_string(),
                    ),
                    ("GET /strava", "200 OK", "{}".into()),
                ]);
            }
            let server = tokio::spawn(async move {
                for (request, status, body) in responses {
                    serve_once(&listener, request, status, &body).await;
                }
            });

            let result = client
                .send(&mut token_override, client.request(Method::GET, "/strava"))
                .await;
            if rejected_installation {
                assert_eq!(result.unwrap().status(), StatusCode::OK);
                assert_eq!(token_override, None);
                assert_eq!(client.token(None).unwrap(), Some(replacement));
            } else {
                assert_eq!(result.unwrap_err().message, REQUEST_FAILED);
                assert_eq!(token_override, Some("c".repeat(43)));
                assert_eq!(client.token(None).unwrap(), Some(stored));
            }
            server.await.unwrap();
        }
    }

    #[test]
    fn mobile_sign_in_rewrites_only_the_strava_authorization_endpoint() {
        let query = "client_id=123&redirect_uri=https%3A%2F%2Fexample.com%2Fstrava%2Fcallback&response_type=code&approval_prompt=auto&scope=activity%3Awrite%2Cread&state=a%2bb+c";
        let url = Url::parse(&format!("https://www.strava.com/oauth/authorize?{query}")).unwrap();
        assert_eq!(
            mobile_authorization_urls(&url),
            Some((
                format!("strava://oauth/mobile/authorize?{query}"),
                format!("https://www.strava.com/oauth/mobile/authorize?{query}")
            ))
        );
        for other in [
            "https://www.strava.com/oauth/mobile/authorize?state=fixture",
            "https://www.strava.com.example.com/oauth/authorize?state=fixture",
        ] {
            assert_eq!(mobile_authorization_urls(&Url::parse(other).unwrap()), None);
        }
    }

    #[tokio::test]
    async fn mobile_completion_accepts_only_the_registered_callback_and_confirms_as_this_installation()
     {
        let token = "b".repeat(43);
        let link = format!("spinbert://strava/complete?confirm={token}");
        for invalid in [
            link.replace("/complete", "/other"),
            link.replace("strava/", "other/"),
            link.replace("spinbert:", "https:"),
            format!("{link}&confirm={token}"),
            format!("{link}#fragment"),
            "spinbert://strava/complete".into(),
        ] {
            assert_eq!(mobile_confirmation(&Url::parse(&invalid).unwrap()), None);
        }
        let dir = tempfile::tempdir().unwrap();
        let service = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = service_client(dir.path());
        client.base = Url::parse(&format!("http://{}", service.local_addr().unwrap())).unwrap();
        let installation = "a".repeat(43);
        let sync = sync(dir.path(), client);
        assert!(!sync.confirm_connection(&token).await.unwrap());
        sync.service_client()
            .unwrap()
            .save_token(&installation)
            .unwrap();
        let url = Url::parse(&link).unwrap();
        let callback = mobile_confirmation(&url).unwrap();
        assert!(sync.confirmations.send(callback.to_owned()).is_err());
        let (direct, (auth, body)) = tokio::join!(
            sync.confirm_connection(callback),
            serve_once(&service, "POST /strava/confirm", "200 OK", "")
        );
        assert!(direct.unwrap());
        assert_eq!(sync.local_automatic(), Some(true));
        assert_eq!(auth, Some(format!("Bearer {installation}")));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"confirm": token})
        );

        let receiver = sync.confirmations.subscribe();
        sync.confirmations.send(callback.to_owned()).unwrap();
        let (result, (auth, body)) = tokio::join!(
            sync.complete_connection(ConfirmationSource::Mobile(receiver)),
            serve_once(&service, "POST /strava/confirm", "200 OK", "")
        );
        result.unwrap();
        assert_eq!(auth, Some(format!("Bearer {installation}")));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"confirm":token})
        );
    }

    #[tokio::test]
    async fn loopback_completion_retries_rejected_tokens_before_linking() {
        let directory = tempfile::tempdir().unwrap();
        let service = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let browser_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let browser_addr = browser_listener.local_addr().unwrap();
        let mut client = service_client(directory.path());
        client.base = Url::parse(&format!("http://{}", service.local_addr().unwrap())).unwrap();
        let http = client.http.clone();
        let installation_token = "a".repeat(43);
        client.save_token(&installation_token).unwrap();
        let sync = sync(directory.path(), client);
        sync.note("Strava sign-in timed out. Try connecting again.");
        let confirmation = "b".repeat(43);

        timeout(Duration::from_secs(5), async {
            let task = tokio::spawn(async move {
                sync.complete_connection(ConfirmationSource::Loopback(browser_listener))
                    .await
                    .unwrap();
                assert_eq!(*sync.message.lock().unwrap(), None);
            });
            let missing = http
                .get(format!("http://{browser_addr}/favicon.ico"))
                .send()
                .await
                .unwrap();
            assert_eq!(missing.status(), StatusCode::NOT_FOUND);
            for (confirmation, status) in [
                ("c".repeat(43), "410 Gone"),
                ("d".repeat(43), "403 Forbidden"),
                (confirmation, "200 OK"),
            ] {
                let reply = http
                    .get(format!(
                        "http://{browser_addr}/strava/complete?confirm={confirmation}"
                    ))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(reply.status(), StatusCode::OK);
                assert_eq!(reply.headers()["cache-control"], "no-store");
                assert_eq!(
                    reply.headers()["content-security-policy"],
                    "default-src 'none'; style-src 'unsafe-inline'"
                );
                let body = reply.text().await.unwrap();
                assert!(body.contains("<h1>Return to Spinbert</h1>"));
                assert!(body.contains("Finish connecting Strava in the app."));

                let (authorization, body) =
                    serve_once(&service, "POST /strava/confirm", status, "").await;
                assert_eq!(authorization, Some(format!("Bearer {installation_token}")));
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                    serde_json::json!({ "confirm": confirmation })
                );
            }
            task.await.unwrap();
            assert!(TcpStream::connect(browser_addr).await.is_err());
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn drain_updates_the_queue_and_status_for_service_responses() {
        let runtime = SessionRuntime::new(true);
        for (status, response, expected_count, expected_message) in [
            (
                "200 OK",
                r#"{"kind":"uploaded"}"#,
                1,
                "Ride uploaded to Strava.",
            ),
            (
                "409 Conflict",
                "",
                0,
                "Strava is disconnected or automatic uploads are off. Check Settings.",
            ),
            (
                "413 Payload Too Large",
                "",
                1,
                "The saved FIT file is too large for the Strava upload service.",
            ),
            (
                "429 Too Many Requests",
                "",
                2,
                "Strava's rate limit was reached. The ride stays queued.",
            ),
            (
                "500 Internal Server Error",
                "",
                2,
                "Strava is unavailable. The ride stays queued.",
            ),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let service = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut client = service_client(directory.path());
            client.base = Url::parse(&format!("http://{}", service.local_addr().unwrap())).unwrap();
            client.save_token(&"a".repeat(43)).unwrap();
            let sync = sync(directory.path(), client);
            sync.set_local(Some(true)).unwrap();
            for id in [
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222",
            ] {
                sync.enqueue(&RecordingStatus {
                    activity_id: Some(id.into()),
                    state: "completed".into(),
                    ..Default::default()
                });
            }
            let before = sync.pending();
            assert_eq!(before.len(), 2);
            let request = format!("GET /strava/rides/{}", before[0]);
            timeout(Duration::from_secs(5), async {
                tokio::join!(
                    sync.drain(&runtime),
                    serve_once(&service, &request, status, response)
                );
            })
            .await
            .unwrap();
            let mut after = sync.pending();
            after.sort();
            let mut expected = before[2 - expected_count..].to_vec();
            expected.sort();
            assert_eq!(after, expected, "{status}");
            assert_eq!(sync.enabled(), expected_count != 0, "{status}");
            assert_eq!(
                sync.message.lock().unwrap().as_deref(),
                Some(expected_message),
                "{status}"
            );
        }
    }

    #[test]
    fn offline_opt_out_survives_restart_and_stale_server_consent() {
        use tauri::Manager;
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let mut client = service_client(directory.path());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            client.base =
                Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
            drop(listener);
            client.save_token(&"a".repeat(43)).unwrap();
            let installation = Arc::new(sync(directory.path(), client));
            installation.set_local(Some(true)).unwrap();
            let app = tauri::test::mock_builder()
                .manage(installation.clone())
                .build(tauri::test::mock_context(tauri::test::noop_assets()))
                .unwrap();
            let ride = RecordingStatus {
                activity_id: Some("11111111-1111-4111-8111-111111111111".into()),
                state: "completed".into(),
                ..Default::default()
            };
            installation.enqueue(&ride);
            assert_eq!(installation.pending().len(), 1);
            assert!(set_strava_automatic(app.state(), false).await.is_err());
            assert!(installation.pending().is_empty());

            let reopened = sync(directory.path(), service_client(directory.path()));
            let server = Connection {
                connected: true,
                automatic: true,
                uploads_available: true,
            };
            assert!(!reopened.reconcile_automatic(Some(&server)));
            reopened.enqueue(&ride);
            assert!(reopened.pending().is_empty());
            // Before explicit opt-outs had a marker, disabling uploads removed this file.
            fs::remove_file(directory.path().join("automatic")).unwrap();
            assert!(!reopened.reconcile_automatic(Some(&server)));
        });
    }

    #[test]
    fn only_confirmed_saves_are_queued_and_opt_out_clears_the_queue() {
        let directory = tempfile::tempdir().unwrap();
        let queue = directory.path().join("queue");
        let sync = sync(&queue, service_client(&queue));
        let id = "11111111-1111-4111-8111-111111111111";
        let mut ride = RecordingStatus {
            activity_id: Some(id.into()),
            state: "completed".into(),
            ..Default::default()
        };
        sync.enqueue(&ride);
        assert!(sync.pending().is_empty());
        sync.set_local(Some(true)).unwrap();
        assert!(sync.reconcile_automatic(Some(&Connection {
            connected: true,
            automatic: true,
            uploads_available: true,
        })));
        assert_eq!(sync.local_automatic(), Some(true));
        ride.state = "finishing".into();
        sync.enqueue(&ride);
        ride.state = "completed".into();
        ride.error = Some("commit failed".into());
        sync.enqueue(&ride);
        assert!(sync.pending().is_empty());
        ride.error = None;
        sync.enqueue(&ride);
        sync.enqueue(&ride);
        assert_eq!(sync.pending(), [id]);
        assert!(sync.reconcile_automatic(None));
        assert_eq!(sync.pending(), [id]);
        assert!(!sync.reconcile_automatic(Some(&Connection {
            connected: false,
            automatic: false,
            uploads_available: true,
        })));
        assert!(sync.pending().is_empty());
        assert_eq!(sync.local_automatic(), None);
    }

    #[tokio::test]
    async fn discarding_a_short_ride_leaves_no_saved_activity_or_strava_upload() {
        let dir = tempfile::tempdir().unwrap();
        let queue = dir.path().join("queue");
        let sync = Arc::new(sync(&queue, service_client(&queue)));
        sync.set_local(Some(true)).unwrap();
        let runtime = SessionRuntime::new(true);
        assert!(runtime.strava.set(sync.clone()).is_ok());
        runtime.initialize_recording(dir.path().into()).await;
        let service = runtime.service().unwrap().unwrap();
        let store = runtime.store().unwrap().unwrap();
        let discarded = "11111111-1111-4111-8111-111111111111";
        let saved = "22222222-2222-4222-8222-222222222222";

        assert!(
            crate::test_support::start(&service, discarded)
                .await
                .unwrap()
                .confirm_short_ride
        );
        let held = store.hold_writer().await;
        let mut discard = std::pin::pin!(runtime.recording_action(
            crate::recording_service::Action::Discard {
                activity_id: discarded.into()
            }
        ));
        assert!(futures::poll!(discard.as_mut()).is_pending());
        let finish = tokio::time::timeout(Duration::from_secs(2), runtime.finish_recording())
            .await
            .unwrap();
        assert!(
            finish
                .unwrap_err()
                .message
                .contains("discard is still pending")
        );
        drop(held);
        assert_eq!(discard.await.unwrap().state, "idle");
        assert!(store.rides(0).await.unwrap().is_empty());
        assert!(sync.pending().is_empty());
        let db = rusqlite::Connection::open(dir.path().join("activities.sqlite")).unwrap();
        assert!(
            !db.prepare("SELECT 1 FROM activities WHERE id=?1")
                .unwrap()
                .exists([discarded])
                .unwrap()
        );

        assert!(
            crate::test_support::start(&service, saved)
                .await
                .unwrap()
                .confirm_short_ride
        );
        assert_eq!(runtime.finish_recording().await.unwrap().state, "completed");
        assert_eq!(store.rides(0).await.unwrap()[0].id, saved);
        assert_eq!(sync.pending(), [saved]);
        assert!(
            runtime
                .recording_action(crate::recording_service::Action::Discard {
                    activity_id: saved.into()
                })
                .await
                .is_err()
        );
    }
}
