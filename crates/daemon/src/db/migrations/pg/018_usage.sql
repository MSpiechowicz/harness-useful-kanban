-- PostgreSQL dialect of 018_usage.sql.
-- What the job's run cost, as the CLI reported it at the end (design 12: cost belongs in the tracking): the
-- runner sends it with the done frame and the daemon stores it as JSON on the job row, so the activity row's
-- embedded job — and with it the ticket timeline — carries tokens, money and duration. Nullable: an older
-- runner reports none.
ALTER TABLE jobs ADD COLUMN usage TEXT CHECK (usage IS NULL OR usage IS JSON);
