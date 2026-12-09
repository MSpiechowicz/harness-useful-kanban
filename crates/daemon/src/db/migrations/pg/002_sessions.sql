-- PostgreSQL dialect of 002_sessions.sql.
-- A browser session. Only the SHA-256 hash of the session id is stored, so a copy of the database cannot sign in.
CREATE TABLE sessions (
  id_hash    TEXT   PRIMARY KEY,
  created_at BIGINT NOT NULL,
  expires_at BIGINT NOT NULL
);
CREATE INDEX sessions_expires ON sessions(expires_at);
