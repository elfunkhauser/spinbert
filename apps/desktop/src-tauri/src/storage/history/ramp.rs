//! Locate the effort on the recording clock, including workouts started during a ride.
use super::*;
use crate::storage::{ActivityStore, events::workout_events, workout_contexts};

impl ActivityStore {
    pub async fn ramp_result(
        &self,
        activity_id: String,
        execution_id: String,
    ) -> Result<Option<FtpTestResult>, StoreError> {
        check_id(&activity_id).map_err(|_| StoreError::InvalidData)?;
        check_id(&execution_id).map_err(|_| StoreError::InvalidData)?;
        self.run(move |db| {
            db.ramp_result(
                &activity_id,
                Some(&execution_id),
                &db.samples(&activity_id)?,
            )
        })
        .await
    }
}

impl Database {
    pub(super) fn ramp_result(
        &self,
        activity: &str,
        execution: Option<&str>,
        samples: &[ActivitySample],
    ) -> Result<Option<FtpTestResult>, StoreError> {
        let execution: Option<String> = self.connection.query_row(
            &format!("SELECT execution_id FROM workout_contexts c WHERE activity_id=?1
                AND (?2 IS NULL OR execution_id=?2) AND EXISTS (SELECT 1 FROM activity_events
                WHERE activity_id=?1 AND json_extract(payload,'$.executionId')=c.execution_id AND {WORKOUT_START_EVENT})
                ORDER BY sequence DESC LIMIT 1"), params![activity, execution], |r| r.get(0)).optional()?;
        let Some(execution) = execution else {
            return Ok(None);
        };
        let context = workout_contexts::read_context(&self.connection, &execution)?
            .ok_or(StoreError::InvalidData)?;
        let plan = context.plan();
        let id = &plan.workout().header().id;
        if !is_ftp_test(id) {
            return Ok(None);
        }
        let mut query = self.connection.prepare("SELECT payload FROM activity_events WHERE activity_id=?1 AND json_extract(payload,'$.kind')='workout' AND json_extract(payload,'$.executionId')=?2 ORDER BY sequence")?;
        let mut rows = query.query(params![activity, execution])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            let value = serde_json::from_str(&json).map_err(|_| StoreError::InvalidData)?;
            facts.push(
                workout_events::decode(&value)
                    .ok_or(StoreError::InvalidData)?
                    .1,
            );
        }
        if let Some(ordinal) = crate::storage::workouts::twenty_minute_block(plan) {
            use analysis::TwentyMinuteError::*;
            let result = analysis::score_twenty_minute_effort(
                samples,
                &facts,
                ordinal,
                crate::storage::workouts::TEST_COOLDOWN_SECONDS * 1000,
            );
            return Ok(Some(match result {
                Ok((ftp_watts, average_watts)) => FtpTestResult::TwentyMinute {
                    ftp_watts,
                    average_watts,
                },
                Err(reason) => FtpTestResult::Invalid {
                    reason: match reason {
                        Incomplete => "The 20-minute test block was not completed.",
                        Paused => "The 20-minute test block was paused.",
                        PowerGap => {
                            "Power coverage was incomplete during the 20-minute test block."
                        }
                        OutsideFtpRange => {
                            "The measured power gives an FTP outside the supported range."
                        }
                    }
                    .into(),
                },
            }));
        }
        Ok(
            analysis::score_ramp_effort(samples, &facts, plan).map(|score| {
                FtpTestResult::Ramp(RampFtpEstimate {
                    ftp_watts: score.ftp_watts,
                    best_minute_watts: score.best_minute_watts,
                    reached_ceiling: score.reached_ceiling,
                })
            }),
        )
    }
}
