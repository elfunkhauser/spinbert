use super::*;
use crate::control_io::{ControlEvent, ControlWriter};
use tokio::sync::mpsc;
use training_core::ftms::procedure::Capabilities;

struct Link {
    service: Arc<RecordingService>,
    generation: u64,
    writer: ControlWriter,
    calls: mpsc::Receiver<Vec<u8>>,
}
impl Link {
    async fn ready(rig: &Rig, generation: u64, device: &str, capabilities: Capabilities) -> Self {
        rig.service
            .revoke_control(rig.service.control_snapshot().unwrap().generation);
        rig.wait(|s| s.snapshot.state == State::Disconnected).await;
        let (sent, calls) = mpsc::channel(16);
        let origin = rig.service.origin;
        let writer = ControlWriter::spawn(
            generation,
            rig.service.control_fence(),
            move || origin.elapsed().as_millis() as u64,
            move |bytes| {
                let sent = sent.clone();
                async move {
                    sent.try_send(bytes).unwrap();
                    Ok(())
                }
            },
        );
        rig.service.note_control(ControlEvent::Ready {
            device_id: device.into(),
            generation,
            requested_at_ms: origin.elapsed().as_millis() as u64,
            capabilities,
            writer: writer.clone(),
        });
        rig.wait(|s| s.snapshot.generation == generation && s.snapshot.state == State::Unowned)
            .await;
        Self {
            service: rig.service.clone(),
            generation,
            writer,
            calls,
        }
    }
    async fn next(&mut self) -> Vec<u8> {
        tokio::time::timeout(Duration::from_secs(3), self.calls.recv())
            .await
            .unwrap()
            .unwrap()
    }
    fn ack(&self, opcode: u8) {
        self.service.note_control(ControlEvent::Indication {
            generation: self.generation,
            received_at_ms: self.service.origin.elapsed().as_millis() as u64,
            bytes: vec![0x80, opcode, 1],
        });
    }
    async fn acquire(&mut self, rig: &Rig) {
        assert!(
            self.calls.try_recv().is_err(),
            "Ready alone must not replay workout targets"
        );
        self.service
            .trainer_command(self.generation, TrainerCommand::Acquire)
            .await
            .unwrap();
        assert_eq!(self.next().await, vec![0]);
        self.ack(0);
        rig.wait(|s| s.snapshot.generation == self.generation && s.snapshot.state == State::Owned)
            .await;
        assert!(self.calls.try_recv().is_err());
    }
}
async fn running() -> Rig {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .start_workout(
            erg(&rig),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;
    rig
}

mod admission;
mod cancellation;
