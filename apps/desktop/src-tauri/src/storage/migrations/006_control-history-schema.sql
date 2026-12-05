-- Procedure evidence may arrive after ride completion; never updates ride time/counters.
CREATE TABLE control_procedures (
    sequence INTEGER PRIMARY KEY CHECK(sequence > 0),
    activity_id TEXT NOT NULL REFERENCES activities(id) ON DELETE CASCADE,
    generation TEXT NOT NULL CHECK(length(generation) BETWEEN 1 AND 20),
    operation TEXT NOT NULL CHECK(length(operation) BETWEEN 1 AND 20),
    document TEXT NOT NULL CHECK(json_valid(document) AND length(CAST(document AS BLOB)) <= 4096),
    UNIQUE(activity_id, generation, operation)
) STRICT;
CREATE INDEX control_procedures_activity ON control_procedures(activity_id, sequence);
PRAGMA user_version=6;
