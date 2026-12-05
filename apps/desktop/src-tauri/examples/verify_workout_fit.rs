//! Local acceptance tool for exported Workout files, using the independent decoder.
use fitparser::{FitDataRecord, Value, profile::MesgNum};
fn field<'a>(message: &'a FitDataRecord, name: &str) -> Option<&'a Value> {
    message
        .fields()
        .iter()
        .find(|f| f.name() == name)
        .map(|f| f.value())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("Usage: verify_workout_fit <file.fit>")?;
    let messages = fitparser::from_bytes(&std::fs::read(path)?)?;
    let identity = messages.first().ok_or("Missing File Id")?;
    assert_eq!(identity.kind(), MesgNum::FileId);
    assert_eq!(
        field(identity, "type"),
        Some(&Value::String("workout".into()))
    );
    let workout = messages.get(1).ok_or("Missing Workout")?;
    assert_eq!(workout.kind(), MesgNum::Workout);
    assert_eq!(
        field(workout, "sport"),
        Some(&Value::String("cycling".into()))
    );
    let steps = &messages[2..];
    assert!(!steps.is_empty());
    assert_eq!(
        field(workout, "num_valid_steps"),
        Some(&Value::UInt16(u16::try_from(steps.len())?))
    );
    for (index, step) in steps.iter().enumerate() {
        assert_eq!(step.kind(), MesgNum::WorkoutStep);
        assert_eq!(
            field(step, "message_index"),
            Some(&Value::SInt64(i64::try_from(index)?))
        );
        println!("Step {}", index + 1);
        for value in step.fields() {
            println!("  {} = {:?}", value.name(), value.value());
        }
    }
    println!(
        "Independent CRC/message validation passed: {} cycling workout steps.",
        steps.len()
    );
    Ok(())
}
