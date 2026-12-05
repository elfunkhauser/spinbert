use training_core::{
    ftms::RecordOutcome,
    session::{ConnectionState, Freshness, Session},
};

#[test]
fn reconnect_does_not_inherit_a_previous_devices_layout_policy() {
    use training_core::ftms::NotificationLayout;
    let mut session = Session::default();
    let a = session.begin_connection(0).unwrap();
    session.connected(
        a,
        NotificationLayout::DeclaredPrefix {
            flags: 0x40,
            packet_length: 16,
        },
    );
    let frame = [0x40, 0, 0, 0, 183, 0, 0, 0, 0, 0, 0, 0, 28, 0, 232, 3];
    session.receive(a, 1, &frame);
    session.receive(a, 2, &frame);
    assert_eq!(session.snapshot().power.unwrap().received_at_ms, 2);
    session.disconnected(a);
    let b = session.begin_connection(3).unwrap();
    session.connected(b, NotificationLayout::Standard);
    assert!(matches!(
        session.receive(b, 4, &frame),
        RecordOutcome::Rejected(_)
    ));
    assert_eq!(session.snapshot().freshness, Freshness::Missing);
}

#[test]
fn late_generations_and_cancelled_connects_cannot_restore_power() {
    let mut session = Session::default();
    let a = session.begin_connection(0).unwrap();
    assert!(session.connected(a, training_core::ftms::NotificationLayout::Standard));
    session.receive(a, 10, &[0x41, 0, 183, 0]);
    assert!(session.disconnected(a));
    assert!(!session.connected(a, training_core::ftms::NotificationLayout::Standard));
    let b = session.begin_connection(20).unwrap();
    assert!(session.connected(b, training_core::ftms::NotificationLayout::Standard));
    assert_eq!(
        session.receive(a, 30, &[0x40, 0, 0, 0, 250, 0]),
        RecordOutcome::Ignored
    );
    assert!(!session.disconnected(a));
    assert_eq!(session.snapshot().power, None);
    session.receive(b, 40, &[0x40, 0, 0, 0, 0, 0]);
    assert_eq!(session.snapshot().power.unwrap().watts, 0);
    assert_eq!(session.snapshot().freshness, Freshness::Fresh);
}

#[test]
fn missing_records_and_ticks_do_not_retimestamp_power() {
    let mut session = Session::default();
    let generation = session.begin_connection(0).unwrap();
    session.connected(
        generation,
        training_core::ftms::NotificationLayout::Standard,
    );
    session.receive(generation, 100, &[0x40, 0, 0, 0, 183, 0]);
    session.tick(200);
    // Host receipt may precede the latest tick; valid queued data still keeps its receipt time.
    session.receive(generation, 150, &[0, 0, 0, 0]);
    session.tick(3_099);
    assert_eq!(session.snapshot().freshness, Freshness::Fresh);
    session.tick(3_100);
    assert_eq!(session.snapshot().freshness, Freshness::Stale);
    assert_eq!(session.snapshot().power.unwrap().received_at_ms, 100);
    session.tick(300); // clock rewind cannot make stale samples fresh again
    assert_eq!(session.snapshot().freshness, Freshness::Stale);
}

#[test]
fn malformed_data_never_becomes_current_power() {
    let mut session = Session::default();
    let generation = session.begin_connection(0).unwrap();
    session.connected(
        generation,
        training_core::ftms::NotificationLayout::Standard,
    );
    session.receive(generation, 1, &[0x40, 0, 0, 0, 183]);
    assert_eq!(session.snapshot().freshness, Freshness::Missing);
    assert_eq!(session.snapshot().diagnostic_count, 1);
    session.receive(generation, 2, &[0x40, 0, 0, 0, 236, 255]);
    assert_eq!(session.snapshot().power.unwrap().watts, -20);
    assert_eq!(session.snapshot().diagnostic, None);
    assert!(session.disconnected(generation));
    assert_eq!(session.snapshot().connection, ConnectionState::Disconnected);
    assert_eq!(session.snapshot().freshness, Freshness::Missing);
}

#[test]
fn tick_expires_partial_records_without_any_new_notification() {
    let mut session = Session::default();
    let generation = session.begin_connection(0).unwrap();
    session.connected(
        generation,
        training_core::ftms::NotificationLayout::Standard,
    );
    session.receive(generation, 1, &[0x41, 0, 183, 0]);
    session.tick(3_001);
    assert_eq!(session.snapshot().diagnostic_count, 1);
    assert_eq!(session.snapshot().power, None);
    assert_eq!(
        session.receive(generation, 3_002, &[0, 0, 0, 0]),
        RecordOutcome::Ignored
    );
}
