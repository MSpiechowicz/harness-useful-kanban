-- Many projects (design 14): the single `project` row becomes a `projects` table, and every ticket belongs to one.
-- A project is a git repository on this machine (`repo`) or, for an API forge without a local checkout, a forge
-- repository the runner clones itself. `name` is how the board shows it. The old row, when there is one, becomes
-- project 1, named after its forge slug, else its repository folder, else `default`; existing tickets move into it.
CREATE TABLE projects (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  name        TEXT    NOT NULL UNIQUE,
  repo        TEXT,
  base_ref    TEXT    NOT NULL,
  remote      TEXT    NOT NULL,
  base_branch TEXT    NOT NULL,
  secrets     TEXT    NOT NULL DEFAULT '[]' CHECK (json_valid(secrets)),
  forge       TEXT    NOT NULL CHECK (json_valid(forge)),
  created_at  INTEGER NOT NULL
);

INSERT INTO projects (id, name, repo, base_ref, remote, base_branch, secrets, forge, created_at)
SELECT 1,
       substr(COALESCE(
         json_extract(forge, '$.GitHub.slug'),
         json_extract(forge, '$.Gitea.slug'),
         json_extract(forge, '$.GitLab.slug'),
         NULLIF(replace(trimmed, rtrim(trimmed, replace(trimmed, '/', '')), ''), ''),
         'default'
       ), 1, 64),
       repo, base_ref, remote, base_branch, secrets, forge,
       CAST(strftime('%s', 'now') AS INTEGER) * 1000
FROM (SELECT *, rtrim(COALESCE(repo, ''), '/') AS trimmed FROM project WHERE id = 1);

ALTER TABLE tickets ADD COLUMN project_id INTEGER REFERENCES projects(id);
UPDATE tickets SET project_id = 1 WHERE EXISTS (SELECT 1 FROM projects WHERE id = 1);
CREATE INDEX tickets_project ON tickets(project_id);

DROP TABLE project;
