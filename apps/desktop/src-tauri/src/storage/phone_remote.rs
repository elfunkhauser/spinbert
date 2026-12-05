use super::{ActivityStore, StoreError};

#[derive(Clone)]
pub(crate) struct Pairing {
    pub enabled: bool,
    pub port: u16,
    pub phone: Option<String>,
    pub laptop_name: Option<String>,
    pub paired_ms: Option<i64>,
    pub key_fingerprint: Option<[u8; 32]>,
}
impl ActivityStore {
    pub(crate) async fn phone_pairing(&self) -> Result<Pairing, StoreError> {
        self.run(|db| {
            Ok(db.connection.query_row(
                "SELECT enabled,port,phone,paired_ms,key_fingerprint,laptop_name FROM phone_remote WHERE id=1",
                [],
                |r| {
                    Ok(Pairing {
                        enabled: r.get(0)?,
                        port: r.get(1)?,
                        phone: r.get(2)?,
                        paired_ms: r.get(3)?,
                        key_fingerprint: r.get(4)?,
                        laptop_name: r.get(5)?,
                    })
                },
            )?)
        })
        .await
    }
    pub(crate) async fn save_phone_pairing(&self, pairing: &Pairing) -> Result<(), StoreError> {
        let pairing = pairing.clone();
        self.run_with_maintenance_permit(move |db| {
            db.connection.execute("UPDATE phone_remote SET enabled=?1,phone=?2,paired_ms=?3,key_fingerprint=?4,port=?5,laptop_name=?6 WHERE id=1",
                rusqlite::params![pairing.enabled, pairing.phone, pairing.paired_ms,pairing.key_fingerprint,pairing.port,pairing.laptop_name])?;
            Ok(())
        }).await
    }
}
