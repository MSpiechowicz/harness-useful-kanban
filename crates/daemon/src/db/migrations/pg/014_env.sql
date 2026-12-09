-- PostgreSQL dialect of 014_env.sql.
-- What secret references a role's jobs get, as a JSON object of environment variable name to reference
-- (`{"DATABASE_URL": "op://Dev/app-db/url"}`). The daemon stores references only, never values; the runner
-- resolves them when it runs the job (design 9). The job's row gets the role's env when it is dispatched, so a
-- queued job keeps the references it was queued with.
ALTER TABLE squad ADD COLUMN env TEXT NOT NULL DEFAULT '{}' CHECK (env IS JSON);
ALTER TABLE jobs ADD COLUMN env TEXT NOT NULL DEFAULT '{}' CHECK (env IS JSON);
