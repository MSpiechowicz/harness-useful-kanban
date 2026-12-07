-- The squad's roles grew: scout and planner work the spec station, designer works design (UX), backend and frontend
-- work dev, and security_reviewer works security_review. The jobs table's CHECKs are rebuilt with the new station
-- and role lists (security_review was missing from the station list too). SQLite cannot alter a CHECK, so the
-- table is rebuilt; foreign keys are off while migrations run (see db::open).
CREATE TABLE jobs_new (
  id          INTEGER PRIMARY KEY,
  ticket_id   INTEGER NOT NULL REFERENCES tickets(id),
  station     TEXT    NOT NULL CHECK (station IN ('spec','design','dev','test','review','security_review')),
  role        TEXT    NOT NULL CHECK (role IN ('pm','scout','planner','designer','backend','frontend','tester','reviewer','security_reviewer')),
  round       INTEGER NOT NULL,
  attempt     INTEGER NOT NULL DEFAULT 1,
  seat        TEXT,
  harness     TEXT    NOT NULL,
  model       TEXT,
  state       TEXT    NOT NULL CHECK (state IN ('queued','running','parked','done','failed','cancelled')),
  result      TEXT,
  branch      TEXT,
  head        TEXT,
  effort      TEXT,
  runtime     TEXT    NOT NULL DEFAULT 'process' CHECK (runtime IN ('process','docker')),
  image       TEXT,
  agent       TEXT    NOT NULL DEFAULT '{}' CHECK (json_valid(agent)),
  created_at  INTEGER NOT NULL,
  started_at  INTEGER,
  finished_at INTEGER,
  updated_at  INTEGER NOT NULL,
  UNIQUE (ticket_id, station, round, attempt)
);
-- The old `developer` role split into `backend` and `frontend`; existing jobs become backend jobs.
INSERT INTO jobs_new SELECT id, ticket_id, station, CASE role WHEN 'developer' THEN 'backend' ELSE role END,
  round, attempt, seat, harness, model, state, result,
  branch, head, effort, runtime, image, agent, created_at, started_at, finished_at, updated_at FROM jobs;
DROP TABLE jobs;
ALTER TABLE jobs_new RENAME TO jobs;
CREATE UNIQUE INDEX jobs_one_open ON jobs(ticket_id) WHERE state IN ('queued','running','parked');
CREATE INDEX jobs_queue ON jobs(role, state, id);
CREATE INDEX jobs_ticket ON jobs(ticket_id, station, id);
