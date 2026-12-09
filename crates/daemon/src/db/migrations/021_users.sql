-- Board users (multi-user sign-in, design 12): a username with an Argon2id password hash. A browser session can
-- belong to one (user_id), while a session made from the daemon token has none.
CREATE TABLE users (
  id            INTEGER PRIMARY KEY,
  username      TEXT    NOT NULL UNIQUE,
  password_hash TEXT    NOT NULL,
  created_at    INTEGER NOT NULL
);
ALTER TABLE sessions ADD COLUMN user_id INTEGER REFERENCES users(id);
