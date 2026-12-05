use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
struct Validator {
    path: Vec<usize>,
    ids: BTreeSet<String>,
    steps: Vec<Step>,
    authored_nodes: u64,
    authored_cues: u64,
    text_bytes: usize,
}
impl Validator {
    fn error(&self, field: &'static str, kind: ValidationErrorKind) -> ValidationError {
        ValidationError {
            path: self.path.clone(),
            field,
            kind,
        }
    }
    fn range(
        &self,
        field: &'static str,
        value: u64,
        minimum: u64,
        maximum: u64,
    ) -> Result<(), ValidationError> {
        if (minimum..=maximum).contains(&value) {
            Ok(())
        } else {
            Err(self.error(field, ValidationErrorKind::Range { minimum, maximum }))
        }
    }
    fn text(
        &mut self,
        field: &'static str,
        value: &str,
        maximum: usize,
        required: bool,
    ) -> Result<(), ValidationError> {
        if required && value.trim().is_empty() {
            return Err(self.error(field, ValidationErrorKind::Empty));
        }
        if value.chars().count() > maximum {
            return Err(self.error(
                field,
                ValidationErrorKind::Limit {
                    maximum: maximum as u64,
                },
            ));
        }
        self.text_bytes = self
            .text_bytes
            .checked_add(value.len())
            .filter(|size| *size <= MAX_DOCUMENT_BYTES)
            .ok_or_else(|| {
                self.error(
                    "text_bytes",
                    ValidationErrorKind::Limit {
                        maximum: MAX_DOCUMENT_BYTES as u64,
                    },
                )
            })?;
        Ok(())
    }
    fn id(&mut self, id: &str, unique: bool) -> Result<(), ValidationError> {
        check_id(id).map_err(|kind| self.error("id", kind))?;
        self.text("id", id, 128, false)?;
        if unique && !self.ids.insert(id.to_owned()) {
            return Err(self.error("id", ValidationErrorKind::DuplicateId));
        }
        Ok(())
    }
    fn band(
        &self,
        field: &'static str,
        band: Band,
        minimum: u32,
        maximum: u32,
    ) -> Result<(), ValidationError> {
        band.check(minimum, maximum)
            .map_err(|kind| self.error(field, kind))
    }
    fn step(&mut self, step: &Step) -> Result<Summary, ValidationError> {
        self.id(&step.id, true)?;
        self.text("label", &step.label, 120, false)?;
        self.text("notes", &step.notes, 4096, false)?;
        if let Some(band) = step.cadence_rpm {
            self.band("cadence_rpm", band, 1, 250)?;
        }
        let mut summary = Summary {
            occurrences: 1,
            ..Summary::default()
        };
        match &step.prescription {
            Prescription::Constant { end, target } => {
                match end {
                    EndCondition::TimeMs(ms) => {
                        self.range("duration_ms", *ms, 1000, 86_400_000)?;
                        summary.timed_ms = *ms;
                    }
                    EndCondition::DistanceMm(mm) => {
                        self.range("distance_mm", *mm, 1, 1_000_000_000)?;
                        summary.distance_mm = *mm;
                    }
                    EndCondition::Manual => summary.manual_occurrences = 1,
                }
                match target {
                    Target::Open => {}
                    Target::Power(PowerTarget::Watts(band)) => {
                        self.band("power_watts", *band, 0, MAX_POWER_WATTS)?
                    }
                    Target::Power(PowerTarget::FtpBasisPoints(band)) => {
                        self.band("power_basis_points", *band, 0, MAX_POWER_BASIS_POINTS)?
                    }
                    Target::HeartRate(HeartRateTarget::Bpm(band)) => {
                        self.band("heart_rate_bpm", *band, 1, MAX_HR_BPM)?
                    }
                    Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(band)) => self.band(
                        "heart_rate_basis_points",
                        *band,
                        MIN_HR_BASIS_POINTS,
                        MAX_HR_BASIS_POINTS,
                    )?,
                    Target::Power(PowerTarget::Zone(id))
                    | Target::HeartRate(HeartRateTarget::Zone(id)) => self.id(id, false)?,
                }
            }
            Prescription::TimedPowerRamp {
                duration_ms,
                endpoints,
            } => {
                self.range("duration_ms", *duration_ms, 1000, 86_400_000)?;
                summary.timed_ms = *duration_ms;
                let (from, to, field, maximum) = match endpoints {
                    PowerEndpoints::Watts { from, to } => {
                        (*from, *to, "power_watts", u64::from(MAX_POWER_WATTS))
                    }
                    PowerEndpoints::FtpBasisPoints { from, to } => (
                        *from,
                        *to,
                        "power_basis_points",
                        u64::from(MAX_POWER_BASIS_POINTS),
                    ),
                };
                self.range(field, u64::from(from), 0, maximum)?;
                self.range(field, u64::from(to), 0, maximum)?;
            }
        }
        self.range("cues", step.cues.len() as u64, 0, 16)?;
        self.authored_cues += step.cues.len() as u64;
        self.range("authored_cues", self.authored_cues, 0, MAX_AUTHORED_CUES)?;
        for cue in &step.cues {
            self.text("cue_text", &cue.text, 512, true)?;
            if let CueTiming::AtMs(at) = cue.timing
                && (summary.timed_ms == 0 || at >= summary.timed_ms)
            {
                return Err(self.error("cue_offset_ms", ValidationErrorKind::InvalidCueOffset));
            }
        }
        summary.cue_firings = step.cues.len() as u64;
        Ok(summary)
    }
    fn add(&self, total: &mut Summary, child: Summary, count: u32) -> Result<(), ValidationError> {
        for (field, value, amount, maximum) in [
            (
                "occurrences",
                &mut total.occurrences,
                child.occurrences,
                8192,
            ),
            ("timed_ms", &mut total.timed_ms, child.timed_ms, 86_400_000),
            (
                "distance_mm",
                &mut total.distance_mm,
                child.distance_mm,
                5_000_000_000,
            ),
            (
                "manual_occurrences",
                &mut total.manual_occurrences,
                child.manual_occurrences,
                8192,
            ),
            (
                "cue_firings",
                &mut total.cue_firings,
                child.cue_firings,
                8192,
            ),
        ] {
            *value = amount
                .checked_mul(u64::from(count))
                .and_then(|n| value.checked_add(n))
                .filter(|n| *n <= maximum)
                .ok_or_else(|| self.error(field, ValidationErrorKind::Limit { maximum }))?;
        }
        Ok(())
    }
    fn nodes(
        &mut self,
        draft: Vec<NodeDraft>,
        depth: u8,
    ) -> Result<(Vec<Node>, Summary), ValidationError> {
        if draft.is_empty() {
            return Err(self.error("nodes", ValidationErrorKind::Empty));
        }
        let mut nodes = Vec::new();
        let mut total = Summary::default();
        for (index, node) in draft.into_iter().enumerate() {
            self.path.push(index);
            self.authored_nodes += 1;
            self.range(
                "authored_nodes",
                self.authored_nodes,
                1,
                MAX_AUTHORED_NODES as u64,
            )?;
            match node {
                NodeDraft::Step(step) => {
                    let summary = self.step(&step)?;
                    self.add(&mut total, summary, 1)?;
                    let index = StepIndex(self.steps.len());
                    self.steps.push(step);
                    nodes.push(Node::Step(index));
                }
                NodeDraft::Repeat {
                    id,
                    count,
                    children,
                } => {
                    self.id(&id, true)?;
                    self.range(
                        "repeat_count",
                        u64::from(count),
                        1,
                        u64::from(MAX_REPEAT_COUNT),
                    )?;
                    self.range("repeat_depth", u64::from(depth) + 1, 1, 4)?;
                    let (children, summary) = self.nodes(children, depth + 1)?;
                    self.add(&mut total, summary, count)?;
                    nodes.push(Node::Repeat {
                        id,
                        count,
                        children,
                    });
                }
            }
            self.path.pop();
        }
        Ok((nodes, total))
    }
}

pub(super) fn workout(draft: WorkoutDraft) -> Result<Workout, ValidationError> {
    let mut validator = Validator::default();
    if draft.header.version != DOCUMENT_VERSION {
        return Err(validator.error("version", ValidationErrorKind::UnsupportedVersion));
    }
    validator.id(&draft.header.id, false)?;
    validator.text("name", &draft.header.name, MAX_WORKOUT_NAME_CHARS, true)?;
    let (nodes, summary) = validator.nodes(draft.nodes, 0)?;
    Ok(Workout {
        header: draft.header,
        nodes,
        steps: validator.steps,
        summary,
    })
}
