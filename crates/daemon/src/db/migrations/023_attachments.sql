-- Screenshots on tickets: an image the board uploads (even before its ticket exists, from the New ticket dialog) and
-- the ticket's Markdown links as `![alt](/api/attachments/<id>)`. The bytes live in the database next to the tickets,
-- so a team database shares them. No ticket column: the link in the text is the only tie, and an agent may read an
-- attachment only when the ticket's text names it. `content_type` is one of the four image types the API accepts.
CREATE TABLE attachments (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  content_type TEXT    NOT NULL,
  size         INTEGER NOT NULL,
  data         BLOB    NOT NULL,
  created_at   INTEGER NOT NULL
);
