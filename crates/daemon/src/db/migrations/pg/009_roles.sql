-- PostgreSQL dialect of 009_roles.sql.
-- The squad's roles grew: scout and planner work the spec station, designer works design (UX), backend and frontend
-- work dev, and security_reviewer works security_review. The jobs table's station and role CHECKs are swapped in
-- place (PostgreSQL alters a CHECK; SQLite rebuilt the table). The old `developer` role split into `backend` and
-- `frontend`; existing jobs become backend jobs.
ALTER TABLE jobs DROP CONSTRAINT jobs_station_check;
ALTER TABLE jobs ADD CONSTRAINT jobs_station_check
  CHECK (station IN ('spec','design','dev','test','review','security_review'));
ALTER TABLE jobs DROP CONSTRAINT jobs_role_check;
ALTER TABLE jobs ADD CONSTRAINT jobs_role_check
  CHECK (role IN ('pm','scout','planner','designer','backend','frontend','tester','reviewer','security_reviewer'));
UPDATE jobs SET role = 'backend' WHERE role = 'developer';
