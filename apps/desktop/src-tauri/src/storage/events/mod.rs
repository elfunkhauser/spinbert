pub(crate) mod trainer_baseline_events;
pub(crate) mod trainer_request_events;
pub(crate) mod workout_binding_events;
pub(crate) mod workout_events;

pub(super) fn parse_counter(value: &str) -> Option<u64> {
    let counter: u64 = value.parse().ok()?;
    (counter > 0 && counter.to_string() == value).then_some(counter)
}
