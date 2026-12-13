-- SQLite needs a new station check and separate attempt sequences for the two tracks.
CREATE TABLE jobs_new (
  id          INTEGER PRIMARY KEY,
  ticket_id   INTEGER NOT NULL REFERENCES tickets(id),
  station     TEXT    NOT NULL CHECK (station IN ('backlog','spec','design','dev','test','review','security_review','awaiting_approval','merge') AND (role='pm' OR station NOT IN ('backlog','awaiting_approval','merge'))),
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
INSERT INTO jobs_new SELECT id,ticket_id,station,role,round,attempt,seat,harness,model,state,result,
  branch,head,effort,runtime,image,agent,created_at,started_at,finished_at,updated_at,limits,env,usage,runner,verdict FROM jobs;
DROP TABLE jobs;
ALTER TABLE jobs_new RENAME TO jobs;
CREATE INDEX jobs_queue ON jobs(role, state, id);
CREATE INDEX jobs_ticket ON jobs(ticket_id, station, id);
CREATE UNIQUE INDEX jobs_one_open ON jobs(ticket_id) WHERE role <> 'pm' AND state IN ('queued','running','parked');
CREATE UNIQUE INDEX jobs_pm_open ON jobs(ticket_id) WHERE role = 'pm' AND state IN ('queued','running','parked');
CREATE UNIQUE INDEX jobs_attempt ON jobs(ticket_id, station, round, attempt, (role = 'pm'));
ALTER TABLE jobs ADD COLUMN trigger TEXT CHECK (trigger IN ('intake','review','question','escalation'));
ALTER TABLE jobs ADD COLUMN subject BIGINT;
ALTER TABLE jobs ADD COLUMN retry_of BIGINT;
CREATE INDEX jobs_subject ON jobs(ticket_id, trigger, subject);
ALTER TABLE comments ADD COLUMN kind TEXT NOT NULL DEFAULT 'comment';
ALTER TABLE tickets ADD COLUMN pm_stopped BIGINT;
ALTER TABLE tickets ADD COLUMN pm_reset BIGINT NOT NULL DEFAULT 0;
-- The answer can arrive before or after the runner ends its parked turn.
ALTER TABLE jobs ADD COLUMN turn TEXT CHECK (turn IN ('asking','released'));
ALTER TABLE jobs ADD COLUMN resume_answer TEXT;

-- Answers belong to the ticket even when activity retention prunes the original rows.
CREATE TABLE ticket_answers (
  id BIGINT PRIMARY KEY NOT NULL,
  ticket_id BIGINT NOT NULL REFERENCES tickets(id),
  data TEXT NOT NULL
);
CREATE INDEX ticket_answers_ticket ON ticket_answers(ticket_id, id);
INSERT INTO ticket_answers SELECT id, ticket_id, data FROM activity
  WHERE kind='task.answered' AND ticket_id IS NOT NULL;
