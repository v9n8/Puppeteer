-- Routing policy text for Codex sessions (QO-08, `runs::routing::policy::codex`).
--
-- The QO-T26 spike found that Codex's `spawn_agent` takes a model and a
-- reasoning effort, so a version whose table has a Codex section also stores
-- the text Codex sessions get, built when the version is made and read back as
-- stored on a resume (like `text`). NULL: the version has no Codex section, and
-- Codex sessions started on it get no policy (bound to 0).
ALTER TABLE routing_policies ADD COLUMN codex_text TEXT;
