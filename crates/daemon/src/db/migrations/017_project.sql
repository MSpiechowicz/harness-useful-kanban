-- The project lives in the database now, like the squad (migration 010): one row with the repository jobs work
-- in, the ref and remote approved tickets go to, the declared secret references (names only) and the forge as
-- JSON. A fresh database is seeded from the config file's [project] table when the daemon opens it; afterwards
-- the table is the source of truth and changes through PUT /api/project apply without a restart.
CREATE TABLE project (
  id          INTEGER PRIMARY KEY CHECK (id = 1),
  repo        TEXT,
  base_ref    TEXT NOT NULL,
  remote      TEXT NOT NULL,
  base_branch TEXT NOT NULL,
  secrets     TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(secrets)),
  forge       TEXT NOT NULL CHECK (json_valid(forge))
);
