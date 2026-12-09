-- PostgreSQL dialect of 005_agent.sql.
-- What a job's agent may do and is asked to do beyond the harness's safe defaults, as JSON. A job copies it from
-- its role when it is queued, so a config change needs no re-queue of what is already waiting.
ALTER TABLE jobs ADD COLUMN agent TEXT NOT NULL DEFAULT '{}' CHECK (agent IS JSON);
