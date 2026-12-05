use super::{WorkoutDeviceBinding, decode, payload};
use serde_json::json;

#[test]
fn binding_payload_marks_preparation_and_retains_large_generations_as_canonical_strings() {
    let binding =
        WorkoutDeviceBinding::new("execution".into(), "trainer".into(), u64::MAX).unwrap();
    let value = payload(&binding);
    assert_eq!(
        value,
        json!({"version":1,"kind":"workout_binding","action":"prepared","executionId":"execution","deviceId":"trainer","generation":"18446744073709551615"})
    );
    assert_eq!(decode(&value), Some(binding));
    assert!(value.to_string().len() < 4096);
}
#[test]
fn malformed_bindings_and_unknown_claims_are_rejected() {
    let valid =
        payload(&WorkoutDeviceBinding::new("execution".into(), "trainer".into(), 2).unwrap());
    for (field, value) in [
        ("version", json!(2)),
        ("kind", json!("workout")),
        ("action", json!("applied")),
        ("executionId", json!("")),
        ("deviceId", json!(" ")),
        ("generation", json!(2)),
        ("generation", json!("02")),
        ("generation", json!("+2")),
        ("generation", json!("0")),
        ("generation", json!("18446744073709551616")),
        ("unknown", json!(true)),
    ] {
        let mut malformed = valid.clone();
        malformed[field] = value;
        assert_eq!(decode(&malformed), None, "{field}");
    }
}
