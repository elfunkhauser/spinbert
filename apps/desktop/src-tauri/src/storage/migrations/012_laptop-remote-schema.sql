ALTER TABLE phone_remote ADD COLUMN laptop_name TEXT CHECK(length(CAST(laptop_name AS BLOB)) BETWEEN 1 AND 80);
PRAGMA user_version=12;
