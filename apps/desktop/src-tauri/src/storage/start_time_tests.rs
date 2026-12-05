use super::{ActivityStore, StoreError, tests};
use rusqlite::Connection;

#[tokio::test]
async fn initial_time_anchor_commits_with_data_and_cannot_change_a_started_activity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anchor.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store.create("ride".into(), 1000).await.unwrap();
    store
        .with_database(|db| db.source("ride", "trainer", &serde_json::json!({})))
        .await
        .unwrap();
    let db = Connection::open(&path).unwrap();
    let mut empty = tests::batch(Vec::new());
    empty.start_utc_ms = Some(2000);
    assert_eq!(
        store.append("ride".into(), empty).await,
        Err(StoreError::InvalidData)
    );
    let mut invalid = tests::batch(vec![tests::sample(2, "trainer")]);
    invalid.start_utc_ms = Some(2000);
    assert_eq!(
        store.append("ride".into(), invalid).await,
        Err(StoreError::InvalidData)
    );
    assert_eq!(
        db.query_row(
            "SELECT start_utc_ms FROM activities WHERE id='ride'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1000
    );
    let mut first = tests::batch(vec![tests::sample(1, "trainer")]);
    first.start_utc_ms = Some(2000);
    store.append("ride".into(), first).await.unwrap();
    assert_eq!(
        db.query_row(
            "SELECT start_utc_ms FROM activities WHERE id='ride'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2000
    );
    let mut second = tests::batch(vec![tests::sample(2, "trainer")]);
    second.start_utc_ms = Some(3000);
    assert_eq!(
        store.append("ride".into(), second.clone()).await,
        Err(StoreError::InvalidData)
    );
    assert_eq!(
        db.query_row(
            "SELECT start_utc_ms FROM activities WHERE id='ride'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2000
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM activity_samples", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    second.start_utc_ms = None;
    store.append("ride".into(), second).await.unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM activity_samples", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}
