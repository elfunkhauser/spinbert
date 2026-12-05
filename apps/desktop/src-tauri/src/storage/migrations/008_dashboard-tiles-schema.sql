CREATE TABLE dashboard_tiles (
    position INTEGER PRIMARY KEY NOT NULL,
    metric TEXT NOT NULL UNIQUE
) STRICT;
PRAGMA user_version=8;
