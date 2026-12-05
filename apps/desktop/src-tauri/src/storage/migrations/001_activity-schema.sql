CREATE TABLE activities (
 id TEXT PRIMARY KEY NOT NULL CHECK(length(id) BETWEEN 1 AND 128),
 version INTEGER NOT NULL DEFAULT 1 CHECK(version = 1),
 sport TEXT NOT NULL CHECK(sport = 'cycling'),
 environment TEXT NOT NULL CHECK(environment = 'indoor'),
 start_utc_ms INTEGER NOT NULL, end_utc_ms INTEGER,
 state TEXT NOT NULL CHECK(state IN ('recording','paused','finishing','completed','interrupted')),
 elapsed_ms INTEGER NOT NULL DEFAULT 0 CHECK(elapsed_ms >= 0),
 active_ms INTEGER NOT NULL DEFAULT 0 CHECK(active_ms >= 0 AND active_ms <= elapsed_ms),
 sample_sequence INTEGER NOT NULL DEFAULT 0 CHECK(sample_sequence >= 0),
 event_sequence INTEGER NOT NULL DEFAULT 0 CHECK(event_sequence >= 0),
 interruption_reason TEXT
) STRICT;
CREATE TABLE activity_sources (
 activity_id TEXT NOT NULL REFERENCES activities(id) ON DELETE CASCADE,
 id TEXT NOT NULL CHECK(length(id) BETWEEN 1 AND 128),
 metadata TEXT NOT NULL CHECK(json_valid(metadata)),
 PRIMARY KEY(activity_id,id)
) STRICT;
CREATE TABLE activity_samples (
 activity_id TEXT NOT NULL REFERENCES activities(id) ON DELETE CASCADE,
 sequence INTEGER NOT NULL CHECK(sequence > 0),
 start_ms INTEGER NOT NULL CHECK(start_ms >= 0),
 end_ms INTEGER NOT NULL CHECK(end_ms > start_ms AND end_ms-start_ms <= 1000),
 power REAL, heart_rate REAL, cadence REAL, speed REAL,
 metadata TEXT NOT NULL CHECK(json_valid(metadata)),
 distance_m REAL CHECK(distance_m IS NULL OR distance_m >= 0),
 PRIMARY KEY(activity_id,sequence)
) STRICT;
CREATE TABLE activity_events (
 activity_id TEXT NOT NULL REFERENCES activities(id) ON DELETE CASCADE,
 sequence INTEGER NOT NULL CHECK(sequence > 0),
 elapsed_ms INTEGER NOT NULL CHECK(elapsed_ms >= 0),
 payload TEXT NOT NULL CHECK(json_valid(payload)),
 PRIMARY KEY(activity_id,sequence)
) STRICT;
PRAGMA user_version = 1;
