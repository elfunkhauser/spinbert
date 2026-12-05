use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::IpAddr,
};
use tokio::{
    io::BufReader,
    net::{
        TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    task::JoinSet,
};

const ADMISSION_WINDOW: Duration = Duration::from_secs(10);
const MAX_ADMISSIONS: usize = 24;
const MAX_FAILURE_PEERS: usize = 128;
const BACKOFF_RESET: Duration = Duration::from_secs(60);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Admission {
    pending: HashSet<IpAddr>,
    attempts: VecDeque<Instant>,
    failures: HashMap<IpAddr, Failure>,
}

struct Failure {
    at: Instant,
    delay: Duration,
}

pub(super) type PendingPeers = Arc<std::sync::Mutex<Admission>>;

/// A pre-auth handshake slot: at most two in total and one per remote IP.
pub(super) struct HandshakeSlot {
    pending: PendingPeers,
    ip: IpAddr,
}
impl HandshakeSlot {
    pub(super) fn admit(pending: &PendingPeers, ip: IpAddr, now: Instant) -> Option<Self> {
        let mut peers = pending.lock().unwrap();
        while peers
            .attempts
            .front()
            .is_some_and(|at| now.duration_since(*at) >= ADMISSION_WINDOW)
        {
            peers.attempts.pop_front();
        }
        if peers.attempts.len() >= MAX_ADMISSIONS
            || peers.pending.len() >= 2
            || peers
                .failures
                .get(&ip)
                .is_some_and(|failure| now.duration_since(failure.at) < failure.delay)
            || !peers.pending.insert(ip)
        {
            return None;
        }
        peers.attempts.push_back(now);
        Some(Self {
            pending: pending.clone(),
            ip,
        })
    }

    pub(super) fn finish(self, authenticated: bool, now: Instant) {
        let mut peers = self.pending.lock().unwrap();
        let previous = peers.failures.remove(&self.ip);
        if authenticated {
            return;
        }
        let delay = previous
            .filter(|failure| now.duration_since(failure.at) < BACKOFF_RESET)
            .map_or(Duration::from_secs(1), |failure| {
                (failure.delay * 2).min(MAX_BACKOFF)
            });
        if peers.failures.len() >= MAX_FAILURE_PEERS
            && let Some(oldest) = peers
                .failures
                .iter()
                .min_by_key(|(_, failure)| failure.at)
                .map(|(ip, _)| *ip)
        {
            peers.failures.remove(&oldest);
        }
        peers.failures.insert(self.ip, Failure { at: now, delay });
    }
}
impl Drop for HandshakeSlot {
    fn drop(&mut self) {
        self.pending.lock().unwrap().pending.remove(&self.ip);
    }
}

impl Server {
    pub(super) async fn listen(self: Arc<Self>, listener: TcpListener, generation: u64) {
        let pending = PendingPeers::default();
        let mut peers = JoinSet::new();
        loop {
            tokio::select! {
                result = listener.accept() => {
                    let Ok((socket, peer)) = result else { break };
                    let Some(permit) = HandshakeSlot::admit(&pending, peer.ip(), Instant::now()) else { continue };
                    peers.spawn(self.clone().connection(socket, generation, permit));
                }
                _ = peers.join_next(), if !peers.is_empty() => (),
            }
        }
        let mut state = self.state.lock().await;
        if state.generation == generation {
            state.stop();
            (self.notify)();
        }
    }

    async fn connection(
        self: Arc<Self>,
        socket: TcpStream,
        generation: u64,
        permit: HandshakeSlot,
    ) -> io::Result<()> {
        let (reader, mut writer) = socket.into_split();
        let mut reader = BufReader::new(reader);
        let handshake = tokio::time::timeout(TIMEOUT, async {
            let (ephemeral, public_key) = ephemeral_key_pair();
            let challenge = Challenge {
                version: VERSION,
                nonce: random()?,
                public_key,
            };
            write(&mut writer, &challenge).await?;
            let mut buffer = Vec::new();
            let hello: Hello =
                tokio::time::timeout(HELLO_TIMEOUT, read(&mut reader, &mut buffer)).await??;
            let secret = {
                let s = self.state.lock().await;
                if !s.admits((self.awake)())
                    || s.generation != generation
                    || !valid_name(&hello.name)
                {
                    return Err(invalid());
                }
                s.pairing_secret(hello.enroll).ok_or_else(invalid)?
            };
            let session = hello.session_key(&secret, &challenge, ephemeral, &hello.public_key)?;
            verify(&session, b"client", &hello.proof)?;
            Ok((hello, secret, session))
        })
        .await
        .map_err(io::Error::from)
        .flatten();
        let (hello, secret, session) = match handshake {
            Ok(handshake) => handshake,
            Err(error) => {
                permit.finish(false, Instant::now());
                return Err(error);
            }
        };
        let activated = self.activate(generation, secret, hello, &session).await;
        permit.finish(true, Instant::now());
        let (peer, cancelled) = activated?;
        let connected = async {
            write(
                &mut writer,
                &Welcome {
                    proof: derive(&session, b"server"),
                },
            )
            .await?;
            self.serve(peer, session, reader, writer).await
        };
        let result = tokio::select! {
            biased;
            _ = cancelled => Ok(()),
            result = connected => result,
        };
        let mut state = self.state.lock().await;
        if state.peer == peer {
            state.disconnect();
            (self.notify)();
        }
        result
    }

    async fn activate(
        &self,
        generation: u64,
        secret: Key,
        hello: Hello,
        session: &Key,
    ) -> io::Result<(u64, oneshot::Receiver<()>)> {
        let mut s = self.state.lock().await;
        // The code may expire, be replaced, or be consumed before activation.
        let current = s.pairing_secret(hello.enroll);
        if !s.admits((self.awake)()) || s.generation != generation || current != Some(secret) {
            return Err(invalid());
        }
        if hello.enroll {
            let key = derive(session, b"paired-key");
            let mut pairing = s.pairing.clone();
            pairing.phone = Some(hello.name);
            let pruned = commit_pairing(&self.store, &self.path, s.key, key, &mut pairing, STORAGE)
                .await
                .map_err(|_| invalid())?;
            s.key = Some(key);
            s.clear_code();
            s.pairing = pairing;
            if !pruned {
                s.settings.error = Some("Could not remove the previous phone remote key.".into());
            }
        }
        s.disconnect();
        s.peer += 1;
        let (cancel, cancelled) = oneshot::channel();
        s.active = Some(ActivePhone {
            _cancel: cancel,
            #[cfg(target_os = "macos")]
            _activity: super::super::network::RemoteActivity::begin(),
        });
        (self.notify)();
        Ok((s.peer, cancelled))
    }

    async fn request(
        &self,
        peer: u64,
        seq: u32,
        body: &str,
    ) -> Result<oneshot::Receiver<PhoneResult>, &'static str> {
        if (self.closing)() {
            return Err("The laptop is closing.");
        }
        let command: PhoneCommand =
            serde_json::from_str(body).map_err(|_| "Unsupported phone command.")?;
        if let PhoneCommand::Power { delta, .. } = &command {
            training_core::input::PowerNudge::try_from(*delta)
                .map_err(|_| "Unsupported power adjustment.")?;
        }
        let mut state = self.state.lock().await;
        if peer != state.peer || state.active.is_none() {
            return Err("Phone command expired.");
        }
        if !state.admits((self.awake)()) {
            return Err("The laptop session changed. Reconnect the phone.");
        }
        let id = format!("{peer}-{seq}");
        let (reply, answer) = oneshot::channel();
        state.pending = Some(Pending {
            id: id.clone(),
            command: Some(command.clone()),
            cancel: None,
            reply,
        });
        if !(self.dispatch)(PhoneRequest { id, command }) {
            state.pending.take();
            return Err("The laptop controls are unavailable.");
        }
        Ok(answer)
    }

    async fn serve(
        &self,
        peer: u64,
        session: Key,
        mut reader: BufReader<OwnedReadHalf>,
        mut writer: OwnedWriteHalf,
    ) -> io::Result<()> {
        let mut incoming = Direction::new(&session, b"to-laptop-cipher");
        let mut outgoing = Direction::new(&session, b"to-phone-cipher");
        let mut latest = self.latest.subscribe();
        latest.mark_changed();
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut buffer = Vec::new();
        let mut waiting = None;
        loop {
            let message = tokio::select! {
                frame = read(&mut reader, &mut buffer) => {
                    let (seq, body) = incoming.open(frame?)?;
                    let request = if waiting.is_some() {
                        Err("Another phone command is pending.")
                    } else {
                        self.request(peer, seq, &body).await
                    };
                    match request {
                        Ok(answer) => {
                            waiting = Some((seq, Box::pin(tokio::time::timeout(Duration::from_secs(10), answer))));
                            continue;
                        }
                        Err(reason) => PhoneMessage::Result { reply_to: seq, result: PhoneResult::refused(reason) },
                    }
                }
                (seq, answer) = async {
                    let (seq, future) = waiting.as_mut().expect("guarded pending command");
                    (*seq, future.await)
                }, if waiting.is_some() => {
                    waiting = None;
                    let result = match answer {
                        Ok(Ok(result)) => result,
                        _ => {
                            let mut state = self.state.lock().await;
                            if state.peer != peer { return Err(invalid()); }
                            state.pending.take();
                            PhoneResult::refused("The laptop did not confirm the command. Check the current ride before retrying.")
                        }
                    };
                    PhoneMessage::Result { reply_to: seq, result }
                }
                _ = tick.tick() => {
                    if !latest.has_changed().unwrap_or(false) { continue; }
                    let Some((produced, mut status)) = latest.borrow_and_update().clone() else { continue };
                    let age = produced.elapsed();
                    if age > STATUS_MAX_AGE { continue; }
                    status.age_ms = age.as_millis() as u32;
                    PhoneMessage::Status { status: Box::new(status) }
                }
            };
            outgoing.send(&mut writer, message).await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_back_off_only_their_peer_and_success_resets_the_delay() {
        let pending = PendingPeers::default();
        let stranger = IpAddr::from([192, 0, 2, 1]);
        let phone = IpAddr::from([192, 0, 2, 2]);
        let mut now = Instant::now();
        for seconds in [1, 2, 4, 8, 16, 30, 30] {
            HandshakeSlot::admit(&pending, stranger, now)
                .unwrap()
                .finish(false, now);
            HandshakeSlot::admit(&pending, phone, now)
                .unwrap()
                .finish(true, now);
            now += Duration::from_secs(seconds);
            assert!(
                HandshakeSlot::admit(&pending, stranger, now - Duration::from_millis(1)).is_none()
            );
        }
        HandshakeSlot::admit(&pending, stranger, now)
            .unwrap()
            .finish(true, now);
        HandshakeSlot::admit(&pending, stranger, now)
            .unwrap()
            .finish(false, now);
        assert!(HandshakeSlot::admit(&pending, stranger, now + Duration::from_secs(1)).is_some());
    }

    #[test]
    fn admissions_recover_after_the_window_and_old_peer_failures_are_evicted() {
        let pending = PendingPeers::default();
        let mut now = Instant::now();
        let ip = |last| IpAddr::from([192, 0, 2, last]);
        for last in 0..MAX_ADMISSIONS {
            HandshakeSlot::admit(&pending, ip(last as u8), now)
                .unwrap()
                .finish(false, now);
            now += Duration::from_millis(1);
        }
        assert!(HandshakeSlot::admit(&pending, ip(254), now).is_none());
        now += ADMISSION_WINDOW;
        for last in MAX_ADMISSIONS..=MAX_FAILURE_PEERS {
            HandshakeSlot::admit(&pending, ip(last as u8), now)
                .unwrap()
                .finish(false, now);
            now += ADMISSION_WINDOW;
        }
        let peers = pending.lock().unwrap();
        assert_eq!(peers.failures.len(), MAX_FAILURE_PEERS);
        assert!(!peers.failures.contains_key(&ip(0)));
        assert!(peers.failures.contains_key(&ip(1)));
    }
}
