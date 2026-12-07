-- A unit of work a role does on a ticket at one station. `round` is the ticket's stored round (the key shows it from 1).
-- A job copies its role's harness and model when it is queued.
CREATE TABLE jobs (
  id          INTEGER PRIMARY KEY,
  ticket_id   INTEGER NOT NULL REFERENCES tickets(id),
  station     TEXT    NOT NULL CHECK (station IN ('spec','design','dev','test','review')),
  role        TEXT    NOT NULL CHECK (role IN ('pm','designer','developer','tester','reviewer')),
  round       INTEGER NOT NULL,
  attempt     INTEGER NOT NULL DEFAULT 1,
  seat        TEXT,
  harness     TEXT    NOT NULL,
  model       TEXT,
  state       TEXT    NOT NULL CHECK (state IN ('queued','running','parked','done','failed','cancelled')),
  result      TEXT,
  created_at  INTEGER NOT NULL,
  started_at  INTEGER,
  finished_at INTEGER,
  updated_at  INTEGER NOT NULL,
  UNIQUE (ticket_id, station, round, attempt)
);
-- One open job per ticket.
CREATE UNIQUE INDEX jobs_one_open ON jobs(ticket_id) WHERE state IN ('queued','running','parked');
CREATE INDEX jobs_queue ON jobs(role, state, id);
CREATE INDEX jobs_ticket ON jobs(ticket_id, station, id);
