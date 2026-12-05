use crate::ftms::{FtmsError, NotificationLayout, PowerSample, RecordAssembler, RecordOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    Missing,
    Fresh,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub generation: u64,
    pub connection: ConnectionState,
    pub freshness: Freshness,
    pub power: Option<PowerSample>,
    pub received_packets: u64,
    pub diagnostic_count: u64,
    pub diagnostic: Option<FtmsError>,
}

#[derive(Debug, Default)]
pub struct Session {
    generation: u64,
    connection: ConnectionState,
    assembler: RecordAssembler,
    power: Option<PowerSample>,
    now_ms: u64,
    received_packets: u64,
    diagnostic_count: u64,
    diagnostic: Option<FtmsError>,
}

impl Session {
    pub fn begin_connection(&mut self, now_ms: u64) -> Option<u64> {
        self.generation = self.generation.checked_add(1)?;
        self.connection = ConnectionState::Connecting;
        self.assembler.reset();
        self.power = None;
        self.now_ms = self.now_ms.max(now_ms);
        self.received_packets = 0;
        self.diagnostic_count = 0;
        self.diagnostic = None;
        Some(self.generation)
    }

    pub fn connected(&mut self, generation: u64, layout: NotificationLayout) -> bool {
        if generation != self.generation || self.connection != ConnectionState::Connecting {
            return false;
        }
        self.connection = ConnectionState::Connected;
        self.assembler = RecordAssembler::with_layout(layout);
        true
    }

    pub fn disconnected(&mut self, generation: u64) -> bool {
        if generation != self.generation || self.connection == ConnectionState::Disconnected {
            return false;
        }
        self.connection = ConnectionState::Disconnected;
        self.assembler.reset();
        self.power = None;
        self.diagnostic = None;
        true
    }

    pub fn receive(&mut self, generation: u64, received_at_ms: u64, bytes: &[u8]) -> RecordOutcome {
        if generation != self.generation || self.connection != ConnectionState::Connected {
            return RecordOutcome::Ignored;
        }
        self.now_ms = self.now_ms.max(received_at_ms);
        self.received_packets = self.received_packets.saturating_add(1);
        let outcome = self.assembler.push(received_at_ms, bytes);
        match &outcome {
            RecordOutcome::Complete(record) => {
                if record.power.is_some() {
                    self.power = record.power;
                }
                self.diagnostic = None;
            }
            RecordOutcome::Rejected(error) => {
                self.diagnostic_count = self.diagnostic_count.saturating_add(1);
                self.diagnostic = Some(error.clone());
            }
            _ => {}
        }
        outcome
    }

    pub fn tick(&mut self, now_ms: u64) {
        self.now_ms = self.now_ms.max(now_ms);
        if let Some(error) = self.assembler.expire(self.now_ms) {
            self.diagnostic_count = self.diagnostic_count.saturating_add(1);
            self.diagnostic = Some(error);
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let freshness = match self.power {
            None => Freshness::Missing,
            Some(sample)
                if self.now_ms.saturating_sub(sample.received_at_ms)
                    < crate::activity::Metric::Power.freshness_ms() =>
            {
                Freshness::Fresh
            }
            Some(_) => Freshness::Stale,
        };
        SessionSnapshot {
            generation: self.generation,
            connection: self.connection,
            freshness,
            power: self.power,
            received_packets: self.received_packets,
            diagnostic_count: self.diagnostic_count,
            diagnostic: self.diagnostic.clone(),
        }
    }
}
