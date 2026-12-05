-- Each validated document ID identifies one immutable authored revision.
CREATE TABLE workout_revisions (
    sequence INTEGER PRIMARY KEY CHECK(sequence > 0),
    id TEXT NOT NULL UNIQUE CHECK(length(CAST(id AS BLOB)) BETWEEN 1 AND 128),
    document TEXT NOT NULL CHECK(json_valid(document) AND length(CAST(document AS BLOB)) <= 1048576)
) STRICT;
PRAGMA user_version=4;
