CREATE TABLE metric_sources (
    metric INTEGER PRIMARY KEY CHECK(metric BETWEEN 0 AND 4),
    device_id TEXT NOT NULL,
    channel INTEGER NOT NULL CHECK(channel BETWEEN 0 AND 3)
) STRICT;
PRAGMA user_version=13;
