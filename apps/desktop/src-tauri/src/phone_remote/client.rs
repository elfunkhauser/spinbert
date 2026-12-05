use super::{wire::*, *};
use std::{io, net::SocketAddrV4, time::Duration};
use tokio::{
    io::BufReader,
    net::{
        TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::{mpsc, oneshot, watch},
};

pub(super) struct PairingCode {
    pub address: SocketAddrV4,
    pub key: Key,
    pub name: Option<String>,
}

const INVALID_CODE: &str = "This is not a Spinbert laptop pairing code.";
const VERSION_MISMATCH: &str = "Update Spinbert on this phone and the laptop to the same version.";

pub(super) fn pairing_code(input: &str) -> Result<PairingCode, &'static str> {
    if input.len() > 1024 || input.contains('#') {
        return Err(INVALID_CODE);
    }
    let (authority, _) = input
        .strip_prefix("spinbert-remote://")
        .and_then(|url| url.split_once('?'))
        .ok_or(INVALID_CODE)?;
    let address: SocketAddrV4 = authority.parse().map_err(|_| INVALID_CODE)?;
    let ip = address.ip();
    if address.port() < 1024
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_loopback()
        || ip.is_broadcast()
    {
        return Err(INVALID_CODE);
    }
    let url = tauri::Url::parse(input).map_err(|_| INVALID_CODE)?;
    let mut version = None;
    let mut key = None;
    let mut name = None;
    for (field, value) in url.query_pairs() {
        match (field.as_ref(), value.as_ref()) {
            ("v", text) if version.is_none() => {
                version = Some(text.parse::<u8>().map_err(|_| INVALID_CODE)?);
            }
            ("name", text) if name.is_none() && valid_name(text) => {
                name = Some(text.trim().to_owned())
            }
            ("code", hex) if key.is_none() => {
                key = Some(
                    from_hex(hex)
                        .and_then(|bytes| bytes.try_into().ok())
                        .ok_or(INVALID_CODE)?,
                );
            }
            _ => return Err(INVALID_CODE),
        }
    }
    let key = key.ok_or(INVALID_CODE)?;
    if version.ok_or(INVALID_CODE)? != VERSION {
        return Err(VERSION_MISMATCH);
    }
    Ok(PairingCode { address, key, name })
}

pub(super) struct Request {
    pub command: PhoneCommand,
    pub reply: oneshot::Sender<PhoneResult>,
}

pub(super) struct Client {
    pub(super) read: BufReader<OwnedReadHalf>,
    pub(super) write: OwnedWriteHalf,
    pub(super) out: Direction,
    pub(super) incoming: Direction,
    pub(super) paired: Key,
}
impl Client {
    pub(super) async fn login(address: &str, key: &Key, enroll: bool) -> io::Result<Self> {
        tokio::time::timeout(TIMEOUT, async {
            let (reader, mut writer) = TcpStream::connect(address).await?.into_split();
            let mut reader = BufReader::new(reader);
            let mut buffer = Vec::new();
            let challenge: Challenge = read(&mut reader, &mut buffer).await?;
            if challenge.version != VERSION {
                return Err(io::Error::new(io::ErrorKind::Unsupported, VERSION_MISMATCH));
            }
            let (ephemeral, public_key) = ephemeral_key_pair();
            let mut hello = Hello {
                enroll,
                name: if cfg!(target_os = "ios") {
                    "iPhone"
                } else if cfg!(target_os = "android") {
                    "Android phone"
                } else {
                    "Test phone"
                }
                .into(),
                nonce: random()?,
                proof: [0; 32],
                public_key,
            };
            let session = hello.session_key(key, &challenge, ephemeral, &challenge.public_key)?;
            hello.proof = derive(&session, b"client");
            write(&mut writer, &hello).await?;
            let welcome: Welcome = read(&mut reader, &mut buffer)
                .await
                .map_err(handshake_error)?;
            welcome.authenticate(&session)?;
            Ok(Self {
                read: reader,
                write: writer,
                out: Direction::new(&session, b"to-laptop-cipher"),
                incoming: Direction::new(&session, b"to-phone-cipher"),
                paired: if enroll {
                    derive(&session, b"paired-key")
                } else {
                    *key
                },
            })
        })
        .await?
    }

    pub(super) async fn run(
        mut self,
        mut requests: mpsc::Receiver<Request>,
        mut status: impl FnMut(Box<PhoneStatus>),
    ) -> io::Result<()> {
        let mut buffer = Vec::new();
        let mut pending: Option<(u32, oneshot::Sender<PhoneResult>)> = None;
        loop {
            tokio::select! {
                frame = tokio::time::timeout(Duration::from_secs(15), read(&mut self.read, &mut buffer)) => {
                    let (_, body) = self.incoming.open(frame??)?;
                    match serde_json::from_str(&body).map_err(|_| invalid())? {
                        PhoneMessage::Status { status: value } => status(value),
                        PhoneMessage::Result { reply_to, result } => {
                            let (id, reply) = pending.take().ok_or_else(invalid)?;
                            if id != reply_to { return Err(invalid()); }
                            let _ = reply.send(result);
                        }
                    }
                }
                request = requests.recv() => {
                    let Some(Request { command, reply }) = request else { return Ok(()) };
                    if pending.is_some() {
                        let _ = reply.send(PhoneResult::refused("Another phone command is pending."));
                        continue;
                    }
                    let frame = self.out.seal(command)?;
                    write(&mut self.write, &frame).await?;
                    pending = Some((frame.seq, reply));
                }
            }
        }
    }
}

fn handshake_error(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::UnexpectedEof {
        io::ErrorKind::PermissionDenied.into()
    } else {
        error
    }
}

const LOST: &str = "Laptop not found. Scan the code again.";
pub(super) const AUTH: &str = "Scan the code on your laptop again.";

pub(super) fn connection_error(error: io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::PermissionDenied => AUTH,
        io::ErrorKind::Unsupported => VERSION_MISMATCH,
        _ => LOST,
    }
}

pub(super) enum LinkEvent {
    Status(mpsc::Sender<Request>, Box<PhoneStatus>),
    Offline(Option<&'static str>),
}

pub(super) async fn monitor(
    address: String,
    key: Key,
    mut foreground: watch::Receiver<bool>,
    mut update: impl FnMut(LinkEvent),
) {
    let mut attempt = 0usize;
    loop {
        if !*foreground.borrow_and_update() {
            if foreground.changed().await.is_err() {
                return;
            }
            continue;
        }
        let session = async {
            let client = Client::login(&address, &key, false).await?;
            attempt = 0;
            let (tx, rx) = mpsc::channel(1);
            client
                .run(rx, |status| update(LinkEvent::Status(tx.clone(), status)))
                .await
        };
        tokio::select! {
            biased;
            changed = foreground.changed() => { if changed.is_err() { return; } update(LinkEvent::Offline(None)); continue; }
            result = session => {
                let reason = result.err().map_or(LOST, connection_error);
                update(LinkEvent::Offline(Some(reason)));
            }
        }
        let delay = [1, 2, 5][attempt];
        attempt = (attempt + 1).min(2);
        tokio::select! {
            changed = foreground.changed() => { if changed.is_err() { return; } },
            _ = tokio::time::sleep(Duration::from_secs(delay)) => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_pairing_code_without_echoing_secrets() {
        let base = format!("spinbert-remote://192.168.1.10:41439?v={VERSION}&code=");
        let valid = format!("{base}{}", "ab".repeat(32));
        let code = pairing_code(&valid).unwrap();
        assert_eq!(code.key, [0xab; 32]);
        assert_eq!(code.address.to_string(), "192.168.1.10:41439");
        assert!(code.name.is_none());
        assert_eq!(
            pairing_code(&format!("{valid}&name=My+Laptop"))
                .unwrap()
                .name
                .as_deref(),
            Some("My Laptop")
        );
        for invalid in [
            valid.replace("41439", "0"),
            valid.replace("192.168.1.10", "example.com"),
            valid.replace("192.168.1.10", "127.0.0.1"),
            valid.replace("code=", "k="),
            valid.replace("ab", "zz"),
            format!("{valid}&v={VERSION}"),
            valid[1..].into(),
            valid[..valid.len() - 1].into(),
        ] {
            assert_eq!(pairing_code(&invalid).err(), Some(INVALID_CODE));
        }
    }

    #[tokio::test]
    async fn version_mismatch_tells_the_rider_to_update_both_devices() {
        for version in [VERSION - 1, VERSION + 1] {
            let qr = format!(
                "spinbert-remote://192.168.1.10:41439?v={version}&code={}",
                "ab".repeat(32)
            );
            assert_eq!(pairing_code(&qr).err(), Some(VERSION_MISMATCH));

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let laptop = async {
                let (mut socket, _) = listener.accept().await.unwrap();
                write(
                    &mut socket,
                    &serde_json::json!({ "version": version, "nonce": vec![0; 32] }),
                )
                .await
                .unwrap();
            };
            let (result, ()) = tokio::join!(Client::login(&address, &[0; 32], false), laptop);
            assert_eq!(result.err().map(connection_error), Some(VERSION_MISMATCH));
        }
    }
}
