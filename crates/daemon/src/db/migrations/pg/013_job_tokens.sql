-- PostgreSQL dialect of 013_job_tokens.sql.
-- A scoped token per job: when a runner claims a job, the daemon mints a random token for it and stores only its
-- SHA-256 hash. The token lets the job's agent call the board's MCP server with only that job's task_* tools
-- (design 6). It stops working when the job leaves the open states, by the lookup's join — no cleanup needed.
CREATE TABLE job_tokens (
  token_hash TEXT   PRIMARY KEY,
  job_id     BIGINT NOT NULL REFERENCES jobs(id),
  created_at BIGINT NOT NULL
);
CREATE INDEX job_tokens_job ON job_tokens(job_id);
