CREATE TABLE tickets (
  id          INTEGER PRIMARY KEY,
  title       TEXT    NOT NULL,
  description TEXT    NOT NULL DEFAULT '',
  station     TEXT    NOT NULL CHECK (station IN ('backlog','spec','design','dev','test','review','awaiting_approval','merge','done')),
  round       INTEGER NOT NULL DEFAULT 0,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);
CREATE INDEX tickets_station ON tickets(station, id);

CREATE TABLE activity (
  id        INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused: the SSE cursor
  at        INTEGER NOT NULL,
  ticket_id INTEGER REFERENCES tickets(id),
  kind      TEXT    NOT NULL,
  actor     TEXT    NOT NULL,
  station   TEXT,
  round     INTEGER,
  summary   TEXT    NOT NULL,
  data      TEXT    NOT NULL DEFAULT '{}' CHECK (json_valid(data))
);
CREATE INDEX activity_ticket ON activity(ticket_id, id);
CREATE TRIGGER activity_no_update BEFORE UPDATE ON activity BEGIN SELECT RAISE(ABORT, 'activity log is append-only'); END;
CREATE TRIGGER activity_no_delete BEFORE DELETE ON activity BEGIN SELECT RAISE(ABORT, 'activity log is append-only'); END;

CREATE TABLE preferences (key TEXT PRIMARY KEY, value TEXT NOT NULL);
