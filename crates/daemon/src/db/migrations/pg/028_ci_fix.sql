-- A dedicated backend repair can run while the ticket waits for PR approval.
ALTER TABLE jobs DROP CONSTRAINT jobs_station_check;
ALTER TABLE jobs ADD CONSTRAINT jobs_station_check CHECK (station IN ('backlog','spec','design','dev','test','review','security_review','awaiting_approval','merge') AND (role='pm' OR (role='backend' AND station='awaiting_approval') OR station NOT IN ('backlog','awaiting_approval','merge')));
