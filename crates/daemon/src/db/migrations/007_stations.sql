-- The train gained `security_review` (between review and awaiting_approval; the PM decides per ticket whether a
-- task needs it) and `cancelled` (terminal: an agent found the ticket already implemented or no longer relevant).
-- SQLite cannot alter a CHECK constraint, so the table is rebuilt with the new list; foreign keys are off while
-- migrations run (see db::open).
CREATE TABLE tickets_new (
  id          INTEGER PRIMARY KEY,
  title       TEXT    NOT NULL,
  description TEXT    NOT NULL DEFAULT '',
  spec        TEXT    NOT NULL DEFAULT '',
  acceptance  TEXT    NOT NULL DEFAULT '',
  station     TEXT    NOT NULL CHECK (station IN ('backlog','spec','design','dev','test','review','security_review','awaiting_approval','merge','done','cancelled')),
  round       INTEGER NOT NULL DEFAULT 0,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);
INSERT INTO tickets_new (id, title, description, spec, acceptance, station, round, created_at, updated_at)
  SELECT id, title, description, spec, acceptance, station, round, created_at, updated_at FROM tickets;
DROP TABLE tickets;
ALTER TABLE tickets_new RENAME TO tickets;
CREATE INDEX tickets_station ON tickets(station, id);
