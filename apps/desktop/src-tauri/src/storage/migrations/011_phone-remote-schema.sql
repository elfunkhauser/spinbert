CREATE TABLE phone_remote (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    enabled INTEGER NOT NULL CHECK(enabled IN (0, 1)),
    port INTEGER NOT NULL CHECK(port BETWEEN 1024 AND 65535),
    phone TEXT CHECK(length(CAST(phone AS BLOB)) BETWEEN 1 AND 80),
    paired_ms INTEGER,
    key_fingerprint BLOB CHECK(length(key_fingerprint) = 32),
    CHECK ((phone IS NULL) = (paired_ms IS NULL) AND (phone IS NULL) = (key_fingerprint IS NULL))
) STRICT;
INSERT INTO phone_remote VALUES (1, 0, 41439, NULL, NULL, NULL);
PRAGMA user_version=11;
