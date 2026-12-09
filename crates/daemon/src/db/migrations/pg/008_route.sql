-- PostgreSQL dialect of 008_route.sql.
-- The PM's route for a ticket: the stations it will actually pass through, as a JSON array of station ids, starting
-- at the station the ticket is in when the route is set. Empty means the full train. Moves consume the route.
ALTER TABLE tickets ADD COLUMN route TEXT NOT NULL DEFAULT '[]' CHECK (route IS JSON);
