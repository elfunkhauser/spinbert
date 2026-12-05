-- Immutable effective-dated athlete settings; older activity tables stay unchanged.
CREATE TABLE athlete_settings (
    sequence INTEGER PRIMARY KEY CHECK(sequence > 0),
    revision TEXT NOT NULL UNIQUE CHECK(length(CAST(revision AS BLOB)) BETWEEN 1 AND 128),
    effective_utc_ms INTEGER NOT NULL,
    document TEXT NOT NULL CHECK(json_valid(document) AND length(CAST(document AS BLOB)) <= 65536)
) STRICT;
CREATE INDEX athlete_settings_effective ON athlete_settings(effective_utc_ms DESC, sequence DESC);
PRAGMA user_version=3;
