//! Local acceptance tool: independent decoder, optionally compared with read-only saved facts.
//! Prints counts/durations only, never physiological values or device identities.
use fitparser::{FitDataRecord, Value, profile::MesgNum};
fn field<'a>(message: &'a FitDataRecord, name: &str) -> Option<&'a Value> {
    message
        .fields()
        .iter()
        .find(|f| f.name() == name)
        .map(|f| f.value())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let path = args
        .first()
        .ok_or("Usage: verify_fit <file.fit> [activities.sqlite]")?;
    let bytes = std::fs::read(path)?;
    let messages = fitparser::from_bytes(&bytes)?;
    let session = messages
        .iter()
        .find(|m| m.kind() == MesgNum::Session)
        .ok_or("Missing session")?;
    assert_eq!(
        field(session, "sport"),
        Some(&Value::String("cycling".into()))
    );
    assert_eq!(
        field(session, "sub_sport"),
        Some(&Value::String("indoor_cycling".into()))
    );
    let Some(Value::Float64(elapsed)) = field(session, "total_elapsed_time") else {
        return Err("Missing elapsed duration".into());
    };
    let Some(Value::Float64(active)) = field(session, "total_timer_time") else {
        return Err("Missing active duration".into());
    };
    assert!(active <= elapsed);
    let records: Vec<_> = messages
        .iter()
        .filter(|m| m.kind() == MesgNum::Record)
        .collect();
    assert!(messages.iter().any(|m| m.kind() == MesgNum::FileId));
    assert!(messages.iter().any(|m| m.kind() == MesgNum::Lap));
    assert!(messages.iter().any(|m| m.kind() == MesgNum::Activity));
    if let Some(db_path) = args.get(1) {
        let db = rusqlite::Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let Some(Value::Timestamp(start)) = field(session, "start_time") else {
            return Err("Missing start time".into());
        };
        let (id, stored_elapsed, stored_active): (String, i64, i64) = db.query_row("SELECT id,elapsed_ms,active_ms FROM activities WHERE start_utc_ms>=?1 AND start_utc_ms<?2 AND state IN ('completed','interrupted')", [start.timestamp_millis(),start.timestamp_millis()+1000], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!(*elapsed, stored_elapsed as f64 / 1000.0);
        assert_eq!(*active, stored_active as f64 / 1000.0);
        let (power, hr): (Option<f64>, Option<f64>) = db.query_row("SELECT SUM(power * json_extract(metadata,'$[0][0]')) / SUM(json_extract(metadata,'$[0][0]')), SUM(heart_rate * json_extract(metadata,'$[1][0]')) / SUM(json_extract(metadata,'$[1][0]')) FROM activity_samples WHERE activity_id=?1", [&id], |r| Ok((r.get(0)?,r.get(1)?)))?;
        if let Some(power) = power {
            assert_eq!(
                field(session, "avg_power"),
                Some(&Value::UInt16(power.round() as u16))
            );
        }
        if let Some(hr) = hr {
            assert_eq!(
                field(session, "avg_heart_rate"),
                Some(&Value::UInt8(hr.round() as u8))
            );
        }
        let distances: i64 = db.query_row(
            "SELECT count(distance_m) FROM activity_samples WHERE activity_id=?1",
            [&id],
            |r| r.get(0),
        )?;
        if distances == 0 {
            assert!(records.iter().all(|r| field(r, "distance").is_none()));
            assert!(field(session, "total_distance").is_none());
        } else {
            let stored: f64 = db.query_row(
                "SELECT MAX(distance_m) FROM activity_samples WHERE activity_id=?1",
                [&id],
                |r| r.get(0),
            )?;
            let Some(Value::Float64(exported)) = field(session, "total_distance") else {
                return Err("Missing exported distance".into());
            };
            assert!(
                (exported - stored).abs() <= 0.0051,
                "FIT distance exceeds centimetre rounding"
            );
            let last = records
                .iter()
                .rev()
                .find_map(|r| match field(r, "distance") {
                    Some(Value::Float64(distance)) => Some(*distance),
                    _ => None,
                })
                .ok_or("Missing record distance")?;
            assert!((last - stored).abs() <= 0.0051);
            println!("Distance comparison passed: stored {stored:.6} m, exported {exported:.2} m.");
        }
        println!(
            "Saved facts comparison passed: duration, power/HR summaries and distance presence/precision."
        );
    }
    println!(
        "Independent CRC/message validation passed: {} records, elapsed {:.3} s, active {:.3} s.",
        records.len(),
        elapsed,
        active
    );
    Ok(())
}
