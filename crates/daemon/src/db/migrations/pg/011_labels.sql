-- PostgreSQL dialect of 011_labels.sql.
-- A role may require runner labels (`requires: [gpu]`): the daemon hands its jobs only to runners that
-- advertise every label the role names. Stored as a JSON array of strings.
ALTER TABLE squad ADD COLUMN requires TEXT NOT NULL DEFAULT '[]' CHECK (requires IS JSON);
