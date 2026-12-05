CREATE TABLE deleted_workouts (
    workout_id TEXT PRIMARY KEY NOT NULL CHECK(length(CAST(workout_id AS BLOB)) BETWEEN 1 AND 128),
    deleted_utc_ms INTEGER NOT NULL
) STRICT;
PRAGMA user_version=9;
