-- Immutable execution history; the full source/settings snapshot is self-contained.
CREATE TABLE workout_contexts (
    sequence INTEGER PRIMARY KEY CHECK(sequence > 0),
    execution_id TEXT NOT NULL UNIQUE CHECK(length(CAST(execution_id AS BLOB)) BETWEEN 1 AND 128),
    activity_id TEXT NOT NULL REFERENCES activities(id) ON DELETE CASCADE,
    workout_id TEXT NOT NULL CHECK(length(CAST(workout_id AS BLOB)) BETWEEN 1 AND 128),
    prepared_utc_ms INTEGER NOT NULL,
    document TEXT NOT NULL CHECK(json_valid(document) AND length(CAST(document AS BLOB)) <= 4194304)
) STRICT;
CREATE INDEX workout_contexts_activity ON workout_contexts(activity_id, sequence);
PRAGMA user_version=5;
