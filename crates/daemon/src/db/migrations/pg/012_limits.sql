-- PostgreSQL dialect of 012_limits.sql.
-- Per-role and per-job limits: wall-clock timeout, optionally a cost budget in USD. The job's row gets the
-- role's limits when it is dispatched, so a queued job keeps the limits it was queued with.
ALTER TABLE squad ADD COLUMN limits TEXT NOT NULL DEFAULT '{"timeout_secs":1800}' CHECK (limits IS JSON);
ALTER TABLE jobs ADD COLUMN limits TEXT NOT NULL DEFAULT '{"timeout_secs":1800}' CHECK (limits IS JSON);
