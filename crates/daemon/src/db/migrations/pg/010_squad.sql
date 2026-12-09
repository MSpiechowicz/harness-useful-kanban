-- PostgreSQL dialect of 010_squad.sql.
-- The squad lives in the database now: each role's harness, model, effort, runtime, image, agent config and seats.
-- A fresh database is seeded from the config file's [squad] tables when the daemon opens it (the TOML import);
-- afterwards the table is the source of truth and changes through the API apply without a restart.
CREATE TABLE squad (
  role    TEXT PRIMARY KEY CHECK (role IN ('pm','scout','planner','designer','backend','frontend','tester','reviewer','security_reviewer')),
  harness TEXT NOT NULL CHECK (harness IN ('claude','codex','gemini','vibe','opencode')),
  model   TEXT,
  effort  TEXT CHECK (effort IS NULL OR effort IN ('low','medium','high','xhigh','max')),
  runtime TEXT NOT NULL DEFAULT 'process' CHECK (runtime IN ('process','docker')),
  image   TEXT,
  agent   TEXT NOT NULL DEFAULT '{}' CHECK (agent IS JSON),
  seats   BIGINT NOT NULL CHECK (seats BETWEEN 1 AND 16)
);
