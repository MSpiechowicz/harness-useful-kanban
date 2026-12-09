-- PostgreSQL dialect of 007_stations.sql.
-- The train gained `security_review` (between review and awaiting_approval; the PM decides per ticket whether a
-- task needs it) and `cancelled` (terminal: an agent found the ticket already implemented or no longer relevant).
-- PostgreSQL alters a CHECK constraint instead of rebuilding the table.
ALTER TABLE tickets DROP CONSTRAINT tickets_station_check;
ALTER TABLE tickets ADD CONSTRAINT tickets_station_check
  CHECK (station IN ('backlog','spec','design','dev','test','review','security_review','awaiting_approval','merge','done','cancelled'));
