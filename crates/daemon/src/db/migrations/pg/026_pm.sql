ALTER TABLE jobs DROP CONSTRAINT jobs_station_check;
ALTER TABLE jobs ADD CONSTRAINT jobs_station_check CHECK (station IN ('backlog','spec','design','dev','test','review','security_review','awaiting_approval','merge') AND (role='pm' OR station NOT IN ('backlog','awaiting_approval','merge')));
ALTER TABLE jobs DROP CONSTRAINT jobs_ticket_id_station_round_attempt_key;
DROP INDEX jobs_one_open;
CREATE UNIQUE INDEX jobs_one_open ON jobs(ticket_id) WHERE role <> 'pm' AND state IN ('queued','running','parked');
CREATE UNIQUE INDEX jobs_pm_open ON jobs(ticket_id) WHERE role = 'pm' AND state IN ('queued','running','parked');
CREATE UNIQUE INDEX jobs_attempt ON jobs(ticket_id, station, round, attempt, (role = 'pm'));
ALTER TABLE jobs ADD COLUMN trigger TEXT CHECK (trigger IN ('intake','review','question','escalation'));
ALTER TABLE jobs ADD COLUMN subject BIGINT;
ALTER TABLE jobs ADD COLUMN retry_of BIGINT;
CREATE INDEX jobs_subject ON jobs(ticket_id, trigger, subject);
ALTER TABLE comments ADD COLUMN kind TEXT NOT NULL DEFAULT 'comment';
ALTER TABLE tickets ADD COLUMN pm_stopped BIGINT;
ALTER TABLE tickets ADD COLUMN pm_reset BIGINT NOT NULL DEFAULT 0;
-- The answer can arrive before or after the runner ends its parked turn.
ALTER TABLE jobs ADD COLUMN turn TEXT CHECK (turn IN ('asking','released'));
ALTER TABLE jobs ADD COLUMN resume_answer TEXT;

-- Answers belong to the ticket even when activity retention prunes the original rows.
CREATE TABLE ticket_answers (
  id BIGINT PRIMARY KEY NOT NULL,
  ticket_id BIGINT NOT NULL REFERENCES tickets(id),
  data TEXT NOT NULL
);
CREATE INDEX ticket_answers_ticket ON ticket_answers(ticket_id, id);
INSERT INTO ticket_answers SELECT id, ticket_id, data FROM activity
  WHERE kind='task.answered' AND ticket_id IS NOT NULL;
