-- PostgreSQL dialect of 020_retention.sql.
-- Retention (Settings → Data) prunes old activity rows (docs/backlog.md, "Data"; WS risks), so the log is no
-- longer strictly append-only: the delete trigger goes and the update one stays. Deletes happen only in the
-- retention prune (store::activity::prune).
DROP TRIGGER activity_no_delete ON activity;
