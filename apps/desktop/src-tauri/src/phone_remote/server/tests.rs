use super::*;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::mpsc,
};

struct Rig {
    server: Arc<Server>,
    address: String,
    directory: tempfile::TempDir,
    commands: mpsc::UnboundedReceiver<PhoneRequest>,
    closing: Arc<std::sync::atomic::AtomicBool>,
}
impl Rig {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(
            ActivityStore::open(directory.path().join("activity.sqlite"))
                .await
                .unwrap(),
        );
        let (send, commands) = mpsc::unbounded_channel();
        let closing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let check = closing.clone();
        let server = Server::new(
            store,
            directory.path().to_owned(),
            || (),
            move |request| send.send(request).is_ok(),
            move || check.load(std::sync::atomic::Ordering::SeqCst),
            || Some(0),
        )
        .await
        .unwrap();
        server.configure(Change::Enable).await.unwrap();
        {
            let mut state = server.state.lock().await;
            state.pairing.port = 0;
            state.observe_lock(Some(false), Some(0));
        }
        server.bind(Some(Ipv4Addr::LOCALHOST)).await;
        let address = server.settings().await.address.unwrap();
        server.state.lock().await.pairing.port = address.parse::<SocketAddr>().unwrap().port();
        Self {
            server,
            address,
            directory,
            commands,
            closing,
        }
    }
    async fn code(&self) -> Key {
        self.server.state.lock().await.code.unwrap().0
    }
    async fn enroll(&self) -> Client {
        Client::login(&self.address, &self.code().await, true)
            .await
            .unwrap()
    }
    async fn enrollment_hello(&self, public_key: Key) -> (BufReader<TcpStream>, Challenge, Hello) {
        let mut socket = BufReader::new(TcpStream::connect(&self.address).await.unwrap());
        let challenge: Challenge = read(&mut socket, &mut vec![]).await.unwrap();
        assert_eq!(challenge.version, VERSION);
        let hello = Hello {
            enroll: true,
            name: "Test phone".into(),
            nonce: random().unwrap(),
            proof: [0; 32],
            public_key,
        };
        (socket, challenge, hello)
    }
    async fn restart(&self) -> Arc<Server> {
        Server::new(
            self.server.store.clone(),
            self.directory.path().to_owned(),
            || (),
            |_| true,
            || false,
            || Some(0),
        )
        .await
        .unwrap()
    }
}
fn status(watts: Option<f64>) -> PhoneStatus {
    PhoneStatus {
        age_ms: 0,
        ride_id: Some("ride".into()),
        ride_state: "recording".into(),
        active_ms: "456".into(),
        watts,
        heart_rate: None,
        prescribed_watts: Some(150.),
        trainer_watts: Some(155),
        workout: None,
        error: None,
    }
}

use crate::phone_remote::client::{Client, Request};

#[tokio::test]
async fn reconnect_rejects_a_proof_derived_from_the_pairing_key_and_public_nonces() {
    use hmac::{Hmac, Mac};

    let rig = Rig::new().await;
    let key = rig.enroll().await.paired;
    let mut socket = BufReader::new(TcpStream::connect(&rig.address).await.unwrap());
    let challenge: Challenge = read(&mut socket, &mut vec![]).await.unwrap();
    let nonce = random().unwrap();
    let name = "Test phone";
    let mut legacy_session = Hmac::<Sha256>::new_from_slice(&key).unwrap();
    legacy_session.update(b"spinbert-remote-v3\0login");
    for part in [&challenge.nonce[..], &nonce, name.as_bytes()] {
        legacy_session.update(&(part.len() as u32).to_be_bytes());
        legacy_session.update(part);
    }
    let session = legacy_session.finalize().into_bytes().into();
    write(
        socket.get_mut(),
        &json!({"enroll": false, "name": name, "nonce": nonce, "proof": derive(&session, b"client")}),
    )
    .await
    .unwrap();
    let rejected = read::<_, Welcome>(&mut socket, &mut vec![]).await;
    assert_eq!(rejected.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);
}

#[tokio::test]
async fn expired_pairing_code_requires_explicit_reissue() {
    let rig = Rig::new().await;
    let code = rig.code().await;
    rig.server.state.lock().await.code.as_mut().unwrap().1 = Instant::now();
    assert!(Client::login(&rig.address, &code, true).await.is_err());
    let settings = rig.server.settings().await;
    assert!(settings.qr_svg.is_none());
    assert!(settings.qr_expired);

    rig.server.bind(None).await;
    rig.server.state.lock().await.pairing.port = 0;
    rig.server.bind(Some(Ipv4Addr::LOCALHOST)).await;
    let settings = rig.server.settings().await;
    let address: SocketAddr = settings.address.unwrap().parse().unwrap();
    rig.server.state.lock().await.pairing.port = address.port();
    assert!(settings.qr_svg.is_none());
    assert!(settings.qr_expired);

    rig.server.configure(Change::Pair).await.unwrap();
    let settings = rig.server.settings().await;
    assert!(settings.qr_svg.is_some());
    assert!(!settings.qr_expired);
    let fresh = rig.code().await;
    assert_ne!(fresh, code);
    Client::login(&address.to_string(), &fresh, true)
        .await
        .unwrap();
}

#[tokio::test]
async fn recorded_enrollment_and_the_qr_cannot_reproduce_the_stored_key() {
    use hmac::{Hmac, Mac};

    let rig = Rig::new().await;
    let code = rig.code().await;
    let (ephemeral, public_key) = ephemeral_key_pair();
    let (mut socket, challenge, mut hello) = rig.enrollment_hello(public_key).await;
    let session = hello
        .session_key(&code, &challenge, ephemeral, &challenge.public_key)
        .unwrap();
    hello.proof = derive(&session, b"client");
    write(socket.get_mut(), &hello).await.unwrap();
    let confirmation: Welcome = read(&mut socket, &mut vec![]).await.unwrap();
    confirmation.authenticate(&session).unwrap();
    let stored = rig.restart().await.state.lock().await.key.unwrap();
    assert_eq!(stored, derive(&session, b"paired-key"));

    let domain = b"spinbert-remote-v2\0";
    let mut session = Hmac::<Sha256>::new_from_slice(&code).unwrap();
    session.update(domain);
    session.update(b"enroll");
    for part in [&challenge.nonce[..], &hello.nonce, hello.name.as_bytes()] {
        session.update(&(part.len() as u32).to_be_bytes());
        session.update(part);
    }
    let mut key = Hmac::<Sha256>::new_from_slice(&session.finalize().into_bytes()).unwrap();
    key.update(domain);
    key.update(b"paired-key");
    assert_ne!(stored, Key::from(key.finalize().into_bytes()));
}

#[tokio::test]
async fn laptop_rejects_low_order_and_modified_phone_keys_without_consuming_the_code() {
    let rig = Rig::new().await;
    let code = rig.code().await;
    let (mut socket, _, hello) = rig.enrollment_hello([0; 32]).await;
    write(socket.get_mut(), &hello).await.unwrap();
    let rejected = read::<_, Welcome>(&mut socket, &mut vec![]).await;
    assert_eq!(rejected.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);

    tokio::time::sleep(Duration::from_secs(1)).await;
    let (ephemeral, public_key) = ephemeral_key_pair();
    let (mut socket, challenge, mut hello) = rig.enrollment_hello(public_key).await;
    let session = hello
        .session_key(&code, &challenge, ephemeral, &challenge.public_key)
        .unwrap();
    hello.proof = derive(&session, b"client");
    // X25519 ignores this bit. Only transcript binding detects the change.
    hello.public_key[31] ^= 0x80;
    write(socket.get_mut(), &hello).await.unwrap();
    let rejected = read::<_, Welcome>(&mut socket, &mut vec![]).await;
    assert_eq!(rejected.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(rig.code().await, code);
    assert!(rig.restart().await.state.lock().await.key.is_none());
}

#[test]
fn v2_pairing_key_is_unavailable_after_upgrade() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("remote-key");
    let key = [13; 32];
    std::fs::write(&path, key).unwrap();
    assert_eq!(
        read_pairing_key(&path, Some(Sha256::digest(key).into())).unwrap(),
        None
    );
}

impl Client {
    async fn send(&mut self, body: Value) {
        write(&mut self.write, &self.out.seal(body).unwrap())
            .await
            .unwrap();
    }
    async fn receive(&mut self) -> io::Result<Value> {
        let frame = tokio::time::timeout(Duration::from_secs(2), read(&mut self.read, &mut vec![]))
            .await??;
        let (_, body) = self.incoming.open(frame)?;
        Ok(serde_json::from_str(&body)?)
    }
}

#[tokio::test]
async fn failed_disable_write_stops_the_listener_and_leaves_disable_retryable() {
    let rig = Rig::new().await;
    let mut client = rig.enroll().await;
    let db = rusqlite::Connection::open(rig.directory.path().join("activity.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_disable BEFORE UPDATE ON phone_remote WHEN NEW.enabled=0 BEGIN SELECT RAISE(ABORT,'injected write failure'); END;").unwrap();

    assert_eq!(
        rig.server.configure(Change::Disable).await,
        Err(DISABLE_STORAGE)
    );
    assert!(client.receive().await.is_err());
    assert!(TcpStream::connect(&rig.address).await.is_err());
    let settings = rig.server.settings().await;
    assert_eq!(settings.error.as_deref(), Some(DISABLE_STORAGE));
    assert!(settings.enabled);
    assert!(!settings.connected);
    assert!(rig.server.store.phone_pairing().await.unwrap().enabled);

    db.execute_batch("DROP TRIGGER fail_disable;").unwrap();
    rig.server.configure(Change::Disable).await.unwrap();
    let settings = rig.server.settings().await;
    assert!(!settings.enabled);
    assert_eq!(settings.error, None);
    assert!(!rig.server.store.phone_pairing().await.unwrap().enabled);
}

#[tokio::test]
async fn replacement_keys_survive_restart_on_either_side_of_the_database_commit() {
    let rig = Rig::new().await;
    let original = rig.enroll().await;
    let db = rusqlite::Connection::open(rig.directory.path().join("activity.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_replacement BEFORE UPDATE ON phone_remote BEGIN SELECT RAISE(ABORT,'injected write failure'); END;").unwrap();
    rig.server.configure(Change::Pair).await.unwrap();
    assert!(
        Client::login(&rig.address, &rig.code().await, true)
            .await
            .is_err()
    );
    let staged = std::fs::read(&rig.server.path).unwrap();
    let (keys, rest) = staged.as_chunks::<{ size_of::<Key>() }>();
    let [old, new] = keys else {
        panic!("Expected both keys before saving the fingerprint")
    };
    assert!(rest.is_empty());
    assert_eq!(*old, original.paired);
    assert_eq!(rig.restart().await.state.lock().await.key, Some(*old));

    db.execute_batch("DROP TRIGGER fail_replacement;").unwrap();
    let mut pairing = rig.server.store.phone_pairing().await.unwrap();
    pairing.key_fingerprint = Some(key_fingerprint(new));
    rig.server.store.save_phone_pairing(&pairing).await.unwrap();
    assert_eq!(rig.restart().await.state.lock().await.key, Some(*new));
}

#[tokio::test]
async fn unknown_lock_state_revokes_access_without_refreshing_observation() {
    let rig = Rig::new().await;
    let mut state = rig.server.state.lock().await;
    let observed = state.observed;
    assert!(state.admits(Some(0)));
    assert!(state.observe_lock(None, Some(0)));
    assert!(!state.admits(Some(0)));
    assert_eq!(state.observed, observed);
    assert!(state.observe_lock(Some(false), Some(0)));
    assert!(state.admits(Some(0)));
}

#[tokio::test]
async fn reconnect_skips_expired_status_and_receives_a_current_age() {
    let rig = Rig::new().await;
    let original = rig.enroll().await;
    let key = original.paired;
    drop(original);
    let initial = status(None);
    rig.server.status(initial.clone());
    tokio::time::sleep(STATUS_MAX_AGE).await;
    let mut client = Client::login(&rig.address, &key, false).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), client.receive())
            .await
            .is_err()
    );
    rig.server.status(initial);
    let message = client.receive().await.unwrap();
    let status: PhoneStatus = serde_json::from_value(message["status"].clone()).unwrap();
    assert!(status.age_after(Duration::ZERO) <= STATUS_MAX_AGE);
    assert!(status.age_after(STATUS_MAX_AGE + Duration::from_millis(1)) > STATUS_MAX_AGE);
}
#[tokio::test]
async fn enroll_reconnect_replace_forget_and_backup() {
    let mut rig = Rig::new().await;
    let code = rig.code().await;
    let mut first = rig.enroll().await;
    assert!(rig.server.settings().await.connected);
    assert!(rig.server.settings().await.qr_svg.is_none());
    assert!(Client::login(&rig.address, &code, true).await.is_err());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        Client::login(&rig.address, &random().unwrap(), false)
            .await
            .is_err()
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut second = Client::login(&rig.address, &first.paired, false)
        .await
        .unwrap();
    assert!(first.receive().await.is_err());
    rig.server.configure(Change::Pair).await.unwrap();
    let mut replacement = rig.enroll().await;
    assert!(second.receive().await.is_err());
    assert!(
        Client::login(&rig.address, &first.paired, false)
            .await
            .is_err()
    );
    replacement
        .send(json!({"kind":"pause","seenRide":"ride"}))
        .await;
    let request = rig.commands.recv().await.unwrap();
    let backup = rig.directory.path().join("backup.sqlite");
    rig.server.store.backup(backup.clone()).await.unwrap();
    let data = std::fs::read(&backup).unwrap();
    assert!(
        !data
            .windows(32)
            .any(|v| v == replacement.paired || v == code)
    );
    assert!(
        rusqlite::Connection::open(&backup)
            .unwrap()
            .query_row("SELECT phone FROM phone_remote", [], |r| r
                .get::<_, String>(0))
            .unwrap()
            == "Test phone"
    );
    rig.server.configure(Change::Forget).await.unwrap();
    assert!(replacement.receive().await.is_err());
    assert!(rig.server.claim(&request.id).await.is_err());
    let candidate = rig.server.store.prepare_restore(backup).await.unwrap();
    rig.server.store.restore(candidate).await.unwrap();
    assert!(!rig.server.path.exists());
    assert!(
        rig.server
            .store
            .phone_pairing()
            .await
            .unwrap()
            .phone
            .is_none()
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        Client::login(&rig.address, &replacement.paired, false)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn only_one_outstanding_request_and_latest_status_cross_the_authenticated_socket() {
    let mut rig = Rig::new().await;
    let mut client = rig.enroll().await;
    client
        .send(json!({"kind":"power","delta":5,"seenTarget":155}))
        .await;
    let request = rig.commands.recv().await.unwrap();
    client.send(json!({"kind":"pause","seenRide":"ride"})).await;
    let refused = client.receive().await.unwrap();
    assert_eq!(refused["replyTo"], 2);
    assert_eq!(refused["result"]["kind"], "refused");
    assert!(matches!(
        rig.server.claim(&request.id).await.unwrap().0,
        PhoneCommand::Power {
            delta: 5,
            seen_target: 155
        }
    ));
    assert!(rig.server.claim(&request.id).await.is_err());
    rig.server.result(&request.id, PhoneResult::Ok).await;
    assert_eq!(
        client.receive().await.unwrap(),
        json!({"kind":"result","replyTo":1,"result":{"kind":"ok"}})
    );
    for bad in [
        json!({"kind":"power","delta":200,"seenTarget":155}),
        json!({"kind":"finish"}),
    ] {
        client.send(bad).await;
        assert_eq!(client.receive().await.unwrap()["result"]["kind"], "refused");
    }
    rig.closing.store(true, std::sync::atomic::Ordering::SeqCst);
    client
        .send(json!({"kind":"resume","seenRide":"ride"}))
        .await;
    assert_eq!(
        client.receive().await.unwrap()["result"]["reason"],
        "The laptop is closing."
    );
    rig.closing
        .store(false, std::sync::atomic::Ordering::SeqCst);
    client
        .send(json!({"kind":"resume","seenRide":"ride"}))
        .await;
    let request = rig.commands.recv().await.unwrap();
    rig.server
        .result(
            &request.id,
            PhoneResult::Refused {
                reason: "Reconnect sensors.".into(),
            },
        )
        .await;
    assert_eq!(
        client.receive().await.unwrap()["result"]["reason"],
        "Reconnect sensors."
    );
    for watts in [140., 150., 155.] {
        rig.server.status(status(Some(watts)));
    }
    let status = client.receive().await.unwrap();
    assert_eq!(status["status"]["watts"], 155.);
    assert!(status["status"]["ageMs"].as_u64().unwrap() <= 3000);
    assert_eq!(status["status"]["rideId"], "ride");
    client.send(json!({"kind":"pause","seenRide":"ride"})).await;
    let request = rig.commands.recv().await.unwrap();
    let (_, revoked) = rig.server.claim(&request.id).await.unwrap();
    rig.server.configure(Change::Disable).await.unwrap();
    assert!(revoked.await.is_err());
    assert!(client.receive().await.is_err());
    assert!(rig.server.settings().await.address.is_none());
}

#[tokio::test]
async fn oversized_status_is_skipped_without_disconnecting_or_skipping_a_sequence() {
    let rig = Rig::new().await;
    let mut client = rig.enroll().await;
    let mut oversized = status(None);
    oversized.error = Some("x".repeat(4096));
    rig.server.status(oversized);
    assert!(
        tokio::time::timeout(Duration::from_millis(600), client.receive())
            .await
            .is_err()
    );
    assert!(rig.server.settings().await.connected);
    rig.server.status(status(Some(155.)));
    assert_eq!(client.receive().await.unwrap()["status"]["watts"], 155.);
}

#[test]
fn pending_handshakes_allow_two_in_total_and_one_per_ip() {
    use connection::{HandshakeSlot, PendingPeers};
    let pending = PendingPeers::default();
    let ip = |last| std::net::IpAddr::from([192, 168, 1, last]);
    let admit = |last| HandshakeSlot::admit(&pending, ip(last), Instant::now());
    let first = admit(2).unwrap();
    assert!(admit(2).is_none());
    let second = admit(3).unwrap();
    assert!(admit(4).is_none());
    drop(first);
    let _third = admit(4).unwrap();
    assert!(admit(2).is_none());
    drop(second);
    assert!(admit(3).is_some());
}

#[tokio::test]
async fn pending_handshakes_are_bounded_per_ip_and_time_out_without_blocking_the_listener() {
    let rig = Rig::new().await;
    let mut slow = BufReader::new(TcpStream::connect(&rig.address).await.unwrap());
    let _: Challenge = read(&mut slow, &mut vec![]).await.unwrap();
    let mut extra = TcpStream::connect(&rig.address).await.unwrap();
    assert_eq!(extra.read(&mut [0; 1]).await.unwrap(), 0);
    let started = std::time::Instant::now();
    let eof = tokio::time::timeout(
        HELLO_TIMEOUT + Duration::from_millis(500),
        slow.read(&mut [0; 1]),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(eof, 0);
    let mut retry = BufReader::new(TcpStream::connect(&rig.address).await.unwrap());
    let rejected = read::<_, Challenge>(&mut retry, &mut vec![]).await;
    assert_eq!(rejected.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);
    tokio::time::sleep(Duration::from_secs(1)).await;
    rig.enroll().await;
    assert!(started.elapsed() < TIMEOUT);
    let mut long = BufReader::new(TcpStream::connect(&rig.address).await.unwrap());
    let _: Challenge = read(&mut long, &mut vec![]).await.unwrap();
    long.get_mut().write_all(&[b'x'; 4097]).await.unwrap();
    assert_eq!(long.read(&mut [0; 1]).await.unwrap(), 0);
}

#[tokio::test]
async fn listener_caps_admissions_in_a_window() {
    let rig = Rig::new().await;
    let key = rig.enroll().await.paired;
    for _ in 1..24 {
        Client::login(&rig.address, &key, false).await.unwrap();
    }

    let mut extra = BufReader::new(TcpStream::connect(&rig.address).await.unwrap());
    let rejected = read::<_, Challenge>(&mut extra, &mut vec![]).await;
    assert_eq!(rejected.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);
}

#[tokio::test]
async fn replay_and_modified_frames_disconnect_without_dispatch() {
    let mut rig = Rig::new().await;
    let mut client = rig.enroll().await;
    let frame = client
        .out
        .seal(json!({"kind":"pause","seenRide":"ride"}))
        .unwrap();
    write(&mut client.write, &frame).await.unwrap();
    let request = rig.commands.recv().await.unwrap();
    rig.server.result(&request.id, PhoneResult::Ok).await;
    client.receive().await.unwrap();
    write(&mut client.write, &frame).await.unwrap();
    assert!(client.receive().await.is_err());
    let mut client = Client::login(&rig.address, &client.paired, false)
        .await
        .unwrap();
    let mut frame = serde_json::to_value(
        client
            .out
            .seal(json!({"kind":"pause","seenRide":"ride"}))
            .unwrap(),
    )
    .unwrap();
    // Flip one ciphertext bit so only the AEAD tag check can reject it.
    let mut body = frame["body"].as_str().unwrap().to_owned();
    let flipped = if body.starts_with('0') { "1" } else { "0" };
    body.replace_range(..1, flipped);
    frame["body"] = json!(body);
    write(&mut client.write, &frame).await.unwrap();
    assert!(client.receive().await.is_err());
    assert!(rig.commands.try_recv().is_err());
}

#[tokio::test]
async fn stored_pairing_reconnects_after_restart_and_an_occupied_port_is_reported() {
    let rig = Rig::new().await;
    let mut original = rig.enroll().await;
    rig.server.exit().await;
    assert!(original.receive().await.is_err());
    let restarted = rig.restart().await;
    assert!(restarted.settings().await.enabled);
    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = occupied.local_addr().unwrap();
    {
        let mut state = restarted.state.lock().await;
        state.pairing.port = address.port();
        state.observe_lock(Some(false), Some(0));
    }
    restarted.bind(Some(Ipv4Addr::LOCALHOST)).await;
    let unavailable = restarted.settings().await;
    assert!(unavailable.address.is_none());
    assert!(unavailable.error.unwrap().contains("port is in use"));
    drop(occupied);
    restarted.bind(Some(Ipv4Addr::LOCALHOST)).await;
    assert_eq!(
        restarted.settings().await.address,
        Some(address.to_string())
    );
    let mut client = Client::login(&address.to_string(), &original.paired, false)
        .await
        .unwrap();
    restarted
        .state
        .lock()
        .await
        .observe_lock(Some(true), Some(0));
    assert!(client.receive().await.is_err());
    assert!(restarted.settings().await.address.is_none());
    restarted
        .state
        .lock()
        .await
        .observe_lock(Some(false), Some(0));
    restarted.bind(Some(Ipv4Addr::LOCALHOST)).await;
    let mut client = Client::login(&address.to_string(), &original.paired, false)
        .await
        .unwrap();
    restarted.bind(None).await;
    assert!(client.receive().await.is_err());
    assert!(restarted.settings().await.address.is_none());
}

#[tokio::test]
async fn mobile_monitor_reauthenticates_and_never_replays_an_unconfirmed_command() {
    use crate::phone_remote::client::{LinkEvent, monitor};
    let mut rig = Rig::new().await;
    let client = rig.enroll().await;
    let key = client.paired;
    drop(client);
    let (foreground, lifecycle) = watch::channel(true);
    let (send, mut events) = mpsc::unbounded_channel();
    let task = tokio::spawn(monitor(rig.address.clone(), key, lifecycle, move |event| {
        let _ = send.send(event);
    }));
    let initial = status(Some(150.));
    rig.server.status(initial.clone());
    async fn event(events: &mut mpsc::UnboundedReceiver<LinkEvent>) -> LinkEvent {
        tokio::time::timeout(Duration::from_secs(4), events.recv())
            .await
            .unwrap()
            .unwrap()
    }
    let LinkEvent::Status(tx, status) = event(&mut events).await else {
        panic!("Expected status")
    };
    assert_eq!(status.trainer_watts, Some(155));
    let (reply, answer) = oneshot::channel();
    tx.send(Request {
        command: PhoneCommand::Pause {
            seen_ride: "ride".into(),
        },
        reply,
    })
    .await
    .ok()
    .unwrap();
    let _lost = rig.commands.recv().await.unwrap();
    rig.server
        .state
        .lock()
        .await
        .observe_lock(Some(true), Some(0));
    rig.server.latest.send_replace(None);
    assert!(answer.await.is_err());
    assert!(matches!(
        event(&mut events).await,
        LinkEvent::Offline(Some(_))
    ));
    rig.server
        .state
        .lock()
        .await
        .observe_lock(Some(false), Some(0));
    rig.server.bind(Some(Ipv4Addr::LOCALHOST)).await;
    rig.server.status(initial);
    let LinkEvent::Status(reconnected, _) = event(&mut events).await else {
        panic!("Expected reconnection")
    };
    assert!(tx.is_closed());
    let (reply, answer) = oneshot::channel();
    reconnected
        .send(Request {
            command: PhoneCommand::Resume {
                seen_ride: "ride".into(),
            },
            reply,
        })
        .await
        .ok()
        .unwrap();
    let next = rig.commands.recv().await.unwrap();
    assert!(matches!(next.command, PhoneCommand::Resume { seen_ride } if seen_ride == "ride"));
    rig.server
        .result(
            &next.id,
            PhoneResult::Refused {
                reason: "Ride is already recording.".into(),
            },
        )
        .await;
    assert!(
        matches!(answer.await.unwrap(), PhoneResult::Refused { reason } if reason == "Ride is already recording.")
    );
    foreground.send_replace(false);
    assert!(matches!(event(&mut events).await, LinkEvent::Offline(None)));
    assert!(reconnected.is_closed());
    foreground.send_replace(true);
    assert!(matches!(event(&mut events).await, LinkEvent::Status(_, _)));
    assert!(rig.commands.try_recv().is_err());
    task.abort();
}
