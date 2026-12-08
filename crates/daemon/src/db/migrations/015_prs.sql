-- One pull request per ticket on a forge adapter (design 10): opened when the ticket moves to awaiting_approval,
-- watched by the poller, merged through the forge API on approval. The board card links it. `state` is open until
-- the forge merges or closes it.
CREATE TABLE prs (
  ticket_id  INTEGER PRIMARY KEY REFERENCES tickets(id),
  number     INTEGER NOT NULL,
  url        TEXT    NOT NULL,
  head       TEXT    NOT NULL,
  state      TEXT    NOT NULL CHECK (state IN ('open', 'merged', 'closed')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
