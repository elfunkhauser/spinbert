//! The QR secret never traverses TCP. All MAC inputs are domain-separated and unambiguous.
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Sha256;
use std::{io, time::Duration};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use x25519_dalek::{EphemeralSecret, PublicKey};

pub(super) type Key = [u8; 32];
pub(super) const TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const VERSION: u8 = 5;
const LIMIT: usize = 4096;

pub(super) fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
pub(super) fn random() -> io::Result<Key> {
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|_| io::Error::other("Random source unavailable"))?;
    Ok(key)
}
pub(super) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub(super) fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

pub(super) fn ephemeral_key_pair() -> (EphemeralSecret, Key) {
    let secret = EphemeralSecret::random();
    let public_key = PublicKey::from(&secret).to_bytes();
    (secret, public_key)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Challenge {
    pub version: u8,
    pub nonce: Key,
    #[serde(default)]
    pub public_key: Key,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hello {
    pub enroll: bool,
    pub name: String,
    pub nonce: Key,
    pub proof: Key,
    pub public_key: Key,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Welcome {
    pub proof: Key,
}

#[cfg(any(mobile, test))]
impl Welcome {
    pub fn authenticate(&self, session: &Key) -> io::Result<()> {
        verify(session, b"server", &self.proof).map_err(|_| io::ErrorKind::PermissionDenied.into())
    }
}
fn mac(key: &Key, label: &[u8], parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut mac = Hmac::new_from_slice(key).expect("SHA256 HMAC accepts a 32-byte key");
    mac.update(b"spinbert-remote-v5\0");
    mac.update(label);
    for part in parts {
        mac.update(&(part.len() as u32).to_be_bytes());
        mac.update(part);
    }
    mac
}

pub(super) fn verify(session: &Key, label: &[u8], proof: &Key) -> io::Result<()> {
    mac(session, label, &[])
        .verify_slice(proof)
        .map_err(|_| invalid())
}

impl Hello {
    pub fn session_key(
        &self,
        pairing_secret: &Key,
        challenge: &Challenge,
        ephemeral: EphemeralSecret,
        peer_public: &Key,
    ) -> io::Result<Key> {
        let shared = ephemeral.diffie_hellman(&PublicKey::from(*peer_public));
        if !shared.was_contributory() {
            return Err(invalid());
        }
        // The shared secret supplies forward secrecy. The QR or stored key
        // authenticates the exchange, including the mode and both public keys.
        Ok(mac(
            pairing_secret,
            if self.enroll { b"enroll" } else { b"login" },
            &[
                &[challenge.version],
                &challenge.nonce,
                &self.nonce,
                self.name.as_bytes(),
                &self.public_key,
                &challenge.public_key,
                shared.as_bytes(),
            ],
        )
        .finalize()
        .into_bytes()
        .into())
    }
}
pub(super) fn derive(session: &Key, label: &[u8]) -> Key {
    mac(session, label, &[]).finalize().into_bytes().into()
}

// fill_buf/consume leaves the partial line in caller-owned storage across select! cancellation.
pub(super) async fn read<R: AsyncBufRead + Unpin, T: DeserializeOwned>(
    r: &mut R,
    buffer: &mut Vec<u8>,
) -> io::Result<T> {
    loop {
        let available = r.fill_buf().await?;
        if available.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let newline = available.iter().position(|b| *b == b'\n');
        let count = newline.unwrap_or(available.len());
        if buffer.len() + count > LIMIT {
            return Err(invalid());
        }
        buffer.extend_from_slice(&available[..count]);
        r.consume(count + usize::from(newline.is_some()));
        if newline.is_some() {
            let value = serde_json::from_slice(buffer).map_err(|_| invalid());
            buffer.clear();
            return value;
        }
    }
}
pub(super) async fn write<W: AsyncWrite + Unpin, T: Serialize>(
    w: &mut W,
    value: &T,
) -> io::Result<()> {
    let line = encode_line(value)?.ok_or_else(invalid)?;
    write_line(w, &line).await
}

fn encode_line(value: &impl Serialize) -> io::Result<Option<Vec<u8>>> {
    let mut line = serde_json::to_vec(value).map_err(|_| invalid())?;
    if line.len() > LIMIT {
        return Ok(None);
    }
    line.push(b'\n');
    Ok(Some(line))
}

async fn write_line(w: &mut (impl AsyncWrite + Unpin), line: &[u8]) -> io::Result<()> {
    tokio::time::timeout(TIMEOUT, w.write_all(line)).await?
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    pub(super) seq: u32,
    /// Hex ChaCha20-Poly1305 ciphertext and tag of the JSON message.
    body: String,
}
/// One key per direction and a strictly increasing seq keep every nonce unique.
pub(super) struct Direction {
    cipher: ChaCha20Poly1305,
    seq: u32,
}
impl Direction {
    pub fn new(session: &Key, label: &[u8]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new(&derive(session, label).into()),
            seq: 0,
        }
    }
    fn next(&self) -> io::Result<u32> {
        self.seq.checked_add(1).ok_or_else(invalid)
    }
    fn nonce(seq: u32) -> Nonce {
        let mut nonce = [0; 12];
        nonce[8..].copy_from_slice(&seq.to_be_bytes());
        nonce.into()
    }
    fn frame(&self, value: impl Serialize) -> io::Result<Frame> {
        let body = serde_json::to_vec(&value).map_err(|_| invalid())?;
        let seq = self.next()?;
        let sealed = self
            .cipher
            .encrypt(&Self::nonce(seq), body.as_slice())
            .map_err(|_| invalid())?;
        Ok(Frame {
            seq,
            body: to_hex(&sealed),
        })
    }
    #[cfg(any(mobile, test))]
    pub fn seal(&mut self, value: impl Serialize) -> io::Result<Frame> {
        let frame = self.frame(value)?;
        self.seq = frame.seq;
        Ok(frame)
    }
    #[cfg(any(desktop, test))]
    pub async fn send(
        &mut self,
        writer: &mut (impl AsyncWrite + Unpin),
        message: super::PhoneMessage,
    ) -> io::Result<()> {
        let frame = self.frame(&message)?;
        // A skipped frame reuses its seq safely because its ciphertext never leaves the process.
        let Some(line) = encode_line(&frame)? else {
            return match message {
                super::PhoneMessage::Status { .. } => Ok(()),
                super::PhoneMessage::Result { .. } => Err(invalid()),
            };
        };
        self.seq = frame.seq;
        write_line(writer, &line).await
    }
    pub fn open(&mut self, frame: Frame) -> io::Result<(u32, String)> {
        if frame.seq != self.next()? {
            return Err(invalid());
        }
        let sealed = from_hex(&frame.body).ok_or_else(invalid)?;
        let body = self
            .cipher
            .decrypt(&Self::nonce(frame.seq), sealed.as_slice())
            .map_err(|_| invalid())?;
        let body = String::from_utf8(body).map_err(|_| invalid())?;
        self.seq = frame.seq;
        Ok((frame.seq, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_binds_both_public_keys_and_rejects_a_non_contributory_peer() {
        let code = [17; 32];
        let mut challenge = Challenge {
            version: VERSION,
            nonce: [1; 32],
            public_key: [0; 32],
        };
        let mut hello = Hello {
            enroll: true,
            name: "Test phone".into(),
            nonce: [2; 32],
            proof: [0; 32],
            public_key: [0; 32],
        };
        for (phone_mask, laptop_mask) in [(0x80, 0), (0, 0x80)] {
            let (laptop_secret, laptop_public) = ephemeral_key_pair();
            let (phone_secret, mut phone_public) = ephemeral_key_pair();
            challenge.public_key = laptop_public;
            hello.public_key = phone_public;
            let phone_session = hello
                .session_key(&code, &challenge, phone_secret, &laptop_public)
                .unwrap();

            // X25519 ignores the high bit, so only the transcript changes.
            phone_public[31] ^= phone_mask;
            hello.public_key = phone_public;
            challenge.public_key[31] ^= laptop_mask;
            let laptop_session = hello
                .session_key(&code, &challenge, laptop_secret, &phone_public)
                .unwrap();
            assert_ne!(phone_session, laptop_session);
        }

        challenge.public_key = [0; 32];
        let rejected = hello.session_key(
            &code,
            &challenge,
            EphemeralSecret::random(),
            &challenge.public_key,
        );
        assert_eq!(rejected.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn frames_are_encrypted_and_bound_to_direction_sequence_and_ciphertext() {
        let session = [7; 32];
        let copy = |frame: &Frame| Frame {
            seq: frame.seq,
            body: frame.body.clone(),
        };
        let message = serde_json::json!({"kind": "status", "watts": 155, "heartRate": 142});
        let mut out = Direction::new(&session, b"to-laptop-cipher");
        let frame = out.seal(&message).unwrap();
        let sealed = from_hex(&frame.body).unwrap();
        let plaintext = serde_json::to_vec(&message).unwrap();
        for needle in [&plaintext[..], b"watts", b"155"] {
            assert!(!sealed.windows(needle.len()).any(|w| w == needle));
        }

        let wrong_direction = Direction::new(&session, b"to-phone-cipher").open(copy(&frame));
        assert!(wrong_direction.is_err());
        let mut tampered = copy(&frame);
        let flipped = if tampered.body.starts_with('0') {
            "1"
        } else {
            "0"
        };
        tampered.body.replace_range(..1, flipped);
        let mut incoming = Direction::new(&session, b"to-laptop-cipher");
        assert!(incoming.open(tampered).is_err());
        let (seq, body) = incoming.open(copy(&frame)).unwrap();
        assert_eq!((seq, body.into_bytes()), (1, plaintext));
        assert!(incoming.open(frame).is_err(), "replay");

        let skipped = out.seal(&message).unwrap();
        let next = out.seal(&message).unwrap();
        assert!(incoming.open(next).is_err(), "gap");
        assert!(incoming.open(skipped).is_ok());

        let v3 = serde_json::json!({"seq": 3, "body": "{}", "tag": vec![0; 32]});
        assert!(serde_json::from_value::<Frame>(v3).is_err());
    }
}
