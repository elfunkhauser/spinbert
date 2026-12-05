use super::tests::{batch, sample};
use super::{ActivityStore, Database, unsigned};
use rusqlite::Connection;
use training_core::recording::RecordingState;
#[test]
fn crash_child_fixture() {
    use std::io::{Read, Write};
    let Ok(path) = std::env::var("SPINBERT_CRASH_FIXTURE_PATH") else {
        return;
    };
    let phase = std::env::var("SPINBERT_CRASH_FIXTURE_PHASE").unwrap();
    let mut db = Database::open(path.into()).unwrap();
    db.create("ride", 1000).unwrap();
    db.source("ride", "trainer", &serde_json::json!({}))
        .unwrap();
    if phase != "during_commit" {
        let mut committed = batch((1..=8).map(|i| sample(i, "trainer")).collect());
        if phase == "before_finish" {
            committed.state = RecordingState::Finishing;
        }
        if phase == "after_finish_commit" {
            committed.state = RecordingState::Completed;
            committed.end_utc_ms = Some(9000);
        }
        db.append("ride", &committed).unwrap();
    } else {
        db.connection.execute_batch("BEGIN IMMEDIATE; UPDATE activities SET elapsed_ms=9000,active_ms=9000 WHERE id='ride';").unwrap();
    }
    println!("PRIVATE_CRASH_FIXTURE_READY");
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read_exact(&mut [0]);
    panic!("parent should kill the owned fixture before continuation");
}
#[tokio::test]
async fn killed_writer_recovery_preserves_commit_boundaries_and_never_resumes() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    for phase in [
        "during_commit",
        "after_checkpoint",
        "before_finish",
        "after_finish_commit",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kill.sqlite");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::crash_tests::crash_child_fixture",
                "--nocapture",
            ])
            .env("SPINBERT_CRASH_FIXTURE_PATH", &path)
            .env("SPINBERT_CRASH_FIXTURE_PHASE", phase)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut ready = false;
        for _ in 0..20 {
            let mut line = String::new();
            if stdout.read_line(&mut line).unwrap() == 0 {
                break;
            }
            if line.contains("PRIVATE_CRASH_FIXTURE_READY") {
                ready = true;
                break;
            }
        }
        if !ready {
            let _ = child.kill();
            let _ = child.wait();
            panic!("fixture failed before readiness");
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let store = ActivityStore::open(path.clone()).await.unwrap();
        let recovered = store.recover().await.unwrap();
        let conn = Connection::open(&path).unwrap();
        let (state, durable): (String, u64) = conn
            .query_row(
                "SELECT state,elapsed_ms FROM activities WHERE id='ride'",
                [],
                |r| Ok((r.get(0)?, unsigned(r, 1)?)),
            )
            .unwrap();
        if phase == "after_finish_commit" {
            assert_eq!(state, "completed");
            assert!(recovered.is_empty());
        } else {
            assert_eq!(state, "interrupted");
            assert_eq!(recovered.len(), 1);
        }
        assert_eq!(durable, if phase == "during_commit" { 0 } else { 8000 });
        // Accepted synthetic timeline ends at 9 s; unknown travel is not inserted.
        assert!(9000 - durable < 10_000);
        assert_eq!(
            store
                .with_database(|db| db.samples("ride"))
                .await
                .unwrap()
                .len(),
            if phase == "during_commit" { 0 } else { 8 }
        );
        assert!(store.recover().await.unwrap().is_empty());
        store.close().await.unwrap();
    }
}
