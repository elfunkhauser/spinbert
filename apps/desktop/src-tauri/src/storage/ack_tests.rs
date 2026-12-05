use super::{ActivityStore, StoreError, athlete};
use std::time::Duration;
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, mpsc::SyncSender},
    task::{Context, Poll, Wake, Waker},
};

pub(super) struct InspectAcknowledgement {
    pub(super) maintenance: Arc<tokio::sync::Semaphore>,
    pub(super) observed: SyncSender<usize>,
}
impl Wake for InspectAcknowledgement {
    fn wake(self: Arc<Self>) {
        // Runs inline in oneshot::Sender::send, before the writer continues.
        let _ = self.observed.try_send(self.maintenance.available_permits());
    }
}
#[tokio::test]
async fn immutable_save_acknowledgement_already_releases_maintenance_admission() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    for athlete in [false, true] {
        let release = store.hold_writer().await;
        let (observed, result) = std::sync::mpsc::sync_channel(1);
        let waker = Waker::from(Arc::new(InspectAcknowledgement {
            maintenance: store.maintenance.clone(),
            observed,
        }));
        let mut context = Context::from_waker(&waker);
        let mut saving: Pin<Box<dyn Future<Output = Result<(), StoreError>>>> = if athlete {
            Box::pin(store.save_athlete_settings(athlete::SettingsDocument::decode_json(r#"{"version":1,"revision":"original-athlete","effectiveUtcMs":"100","ftpWatts":240,"maximumHeartRateBpm":null,"powerZones":[],"heartRateZones":[]}"#).unwrap()))
        } else {
            Box::pin(store.save_workout(crate::workout_document::WorkoutDocument::decode_json(r#"{"header":{"version":1,"id":"original-workout","name":"Original acknowledgement sample","sport":"cycling"},"nodes":[{"step":{"id":"manual","prescription":{"constant":{"end":"manual","target":"open"}},"label":"","notes":"","cadenceRpm":null,"cues":[]}}]}"#).unwrap(), None))
        };
        assert!(saving.as_mut().poll(&mut context).is_pending());
        assert_eq!(store.maintenance.available_permits(), 0);
        release.send(()).unwrap();
        assert_eq!(
            result.recv_timeout(Duration::from_secs(2)).unwrap(),
            1,
            "{athlete}: acknowledgement preceded maintenance release"
        );
        assert_eq!(saving.as_mut().poll(&mut context), Poll::Ready(Ok(())));
    }
    store.close().await.unwrap();
}
