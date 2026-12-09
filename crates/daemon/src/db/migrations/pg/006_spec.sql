-- PostgreSQL dialect of 006_spec.sql.
-- The PM's spec and the acceptance criteria of a ticket, written with `ticket_spec`. Empty until the PM writes them.
ALTER TABLE tickets ADD COLUMN spec TEXT NOT NULL DEFAULT '';
ALTER TABLE tickets ADD COLUMN acceptance TEXT NOT NULL DEFAULT '';
