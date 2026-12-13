-- These settings belong to the whole board, across users and daemon restarts.
CREATE TABLE settings (
  key   TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL
);

INSERT INTO settings (key, value) VALUES ('autopilot', 'off');

ALTER TABLE jobs ADD COLUMN verdict TEXT CHECK (verdict IN ('pass', 'changes'));
