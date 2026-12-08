-- Comments on tickets: free text from the user at the board, or from an agent through MCP (design 6). A comment is
-- also logged as a `comment.created` activity row, which carries its id but not its body. `actor` is `user`, `mcp`
-- or `job#<id>`; `job_id` is set for a job's agent.
CREATE TABLE comments (
  id        INTEGER PRIMARY KEY AUTOINCREMENT,
  ticket_id INTEGER NOT NULL REFERENCES tickets(id),
  at        INTEGER NOT NULL,
  actor     TEXT    NOT NULL,
  job_id    INTEGER REFERENCES jobs(id),
  body      TEXT    NOT NULL CHECK (length(body) > 0)
);

CREATE INDEX comments_ticket ON comments (ticket_id, id);
