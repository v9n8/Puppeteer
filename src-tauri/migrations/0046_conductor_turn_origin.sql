-- AU-43: who last handed a Conductor a turn: 'remote' (a paired device or the
-- remote desktop's bridge) or 'local' (this machine). A Conductor's relayed
-- sends and worker launches obey the remote permission ceiling while it is
-- 'remote' (`conductor::relay_origin`). Stored so an app restart or an
-- auto-wake does not forget it.
--
-- NULL: a Conductor from before this column. It counts as local, which is how
-- it behaved until now; every Conductor started from here on is written at its
-- start (`start_conductor`).
ALTER TABLE conductor_sessions ADD COLUMN turn_origin TEXT;
