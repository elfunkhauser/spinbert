CREATE TABLE workout_placement (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    right_column INTEGER NOT NULL CHECK(right_column IN (0, 1))
) STRICT;
INSERT INTO workout_placement VALUES (1, 0);
PRAGMA user_version=10;
