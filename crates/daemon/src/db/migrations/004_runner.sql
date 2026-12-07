-- What a runner needs and reports: the branch and head a job works on, and the effort and runtime its role chose.
-- A job copies them from its role when it is queued (`branch` is set when a runner takes it).
ALTER TABLE jobs ADD COLUMN branch TEXT;
ALTER TABLE jobs ADD COLUMN head TEXT;
ALTER TABLE jobs ADD COLUMN effort TEXT;
ALTER TABLE jobs ADD COLUMN runtime TEXT NOT NULL DEFAULT 'process' CHECK (runtime IN ('process','docker'));
ALTER TABLE jobs ADD COLUMN image TEXT;

-- What a job's agent did while it ran. Not part of the activity log: it is high volume and capped per job.
CREATE TABLE job_events (
  id     INTEGER PRIMARY KEY,
  job_id INTEGER NOT NULL REFERENCES jobs(id),
  at     INTEGER NOT NULL,
  kind   TEXT    NOT NULL CHECK (kind IN ('progress','tool','message','usage','ask')),
  data   TEXT    NOT NULL CHECK (json_valid(data))
);
CREATE INDEX job_events_job ON job_events(job_id, id);
