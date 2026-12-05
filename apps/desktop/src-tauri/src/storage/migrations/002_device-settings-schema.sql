-- Additive migration: explicit per-device wheel circumference; no guessed defaults.
CREATE TABLE device_settings (
    device_id TEXT PRIMARY KEY CHECK(length(trim(device_id)) > 0 AND length(device_id) <= 128),
    wheel_circumference_mm INTEGER NOT NULL CHECK(wheel_circumference_mm > 0 AND wheel_circumference_mm <= 10000)
) STRICT;
PRAGMA user_version=2;
