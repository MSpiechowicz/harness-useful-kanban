-- PostgreSQL dialect of 019_runner.sql.
-- Which runner took the job (design 12, "where: runner (machine)"): the runner sends its `id` in the hello and
-- the daemon records it on the job when it claims it, so the activity row's embedded job says which machine ran
-- it. Nullable: an older runner sends no id.
ALTER TABLE jobs ADD COLUMN runner TEXT;
