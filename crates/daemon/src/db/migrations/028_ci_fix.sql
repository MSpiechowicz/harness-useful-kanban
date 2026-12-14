-- A dedicated backend repair can run while the ticket waits for PR approval.
CREATE TABLE jobs_new (
  id          INTEGER PRIMARY KEY,
  ticket_id   INTEGER NOT NULL REFERENCES tickets(id),
  station     TEXT    NOT NULL CHECK (station IN ('backlog','spec','design','dev','test','review','security_review','awaiting_approval','merge') AND (role='pm' OR (role='backend' AND station='awaiting_approval') OR station NOT IN ('backlog','awaiting_approval','merge'))),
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
  limits      TEXT NOT NULL DEFAULT '{"timeout_secs":1800}' CHECK (json_valid(limits)),
  env         TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(env)),
  usage       TEXT CHECK (usage IS NULL OR json_valid(usage)),
  runner      TEXT,
  verdict     TEXT CHECK (verdict IN ('pass', 'changes'))
);
ALTER TABLE jobs_new ADD COLUMN trigger TEXT CHECK (trigger IN ('intake','review','question','escalation'));
ALTER TABLE jobs_new ADD COLUMN subject BIGINT;
ALTER TABLE jobs_new ADD COLUMN retry_of BIGINT;
ALTER TABLE jobs_new ADD COLUMN turn TEXT CHECK (turn IN ('asking','released'));
ALTER TABLE jobs_new ADD COLUMN resume_answer TEXT;
INSERT INTO jobs_new SELECT * FROM jobs;
DROP TABLE jobs;
ALTER TABLE jobs_new RENAME TO jobs;
CREATE INDEX jobs_queue ON jobs(role, state, id);
CREATE INDEX jobs_ticket ON jobs(ticket_id, station, id);
CREATE UNIQUE INDEX jobs_one_open ON jobs(ticket_id) WHERE role <> 'pm' AND state IN ('queued','running','parked');
CREATE UNIQUE INDEX jobs_pm_open ON jobs(ticket_id) WHERE role = 'pm' AND state IN ('queued','running','parked');
CREATE UNIQUE INDEX jobs_attempt ON jobs(ticket_id, station, round, attempt, (role = 'pm'));
CREATE INDEX jobs_subject ON jobs(ticket_id, trigger, subject);
