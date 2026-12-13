-- PostgreSQL dialect of 027_autopilot_on.sql.
-- The autopilot is on by default: a new ticket in the backlog is picked up without anyone flipping a switch. A
-- board where someone already chose (an `autopilot.updated` row in the activity log) keeps that choice.
UPDATE settings SET value = 'on'
WHERE key = 'autopilot'
  AND NOT EXISTS (SELECT 1 FROM activity WHERE kind = 'autopilot.updated');
