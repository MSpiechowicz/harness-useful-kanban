-- PostgreSQL dialect of 024_runners.sql.
-- The runners that are connected: one row per connection, written by the daemon the runner is connected to and read by
-- every daemon on the database, so a team board sees all of them. `id` is made per connection by the daemon (not the
-- runner's own id, which two connections may share); `runner` is that own id from the hello, when it sent one. The
-- three lists are JSON arrays of what the runner offers, replaced when its capabilities change. `busy` is how many
-- jobs it runs now. A daemon deletes the row when the connection ends; `last_seen` (ms) is touched by a heartbeat, so
-- a row a crashed daemon left behind goes stale and is ignored and pruned.
CREATE TABLE runners (
  id           TEXT   PRIMARY KEY,
  runner       TEXT,
  version      TEXT   NOT NULL,
  harnesses    TEXT   NOT NULL,
  runtimes     TEXT   NOT NULL,
  labels       TEXT   NOT NULL,
  slots        BIGINT NOT NULL,
  busy         BIGINT NOT NULL DEFAULT 0,
  connected_at BIGINT NOT NULL,
  last_seen    BIGINT NOT NULL
);

CREATE INDEX runners_last_seen ON runners (last_seen);
