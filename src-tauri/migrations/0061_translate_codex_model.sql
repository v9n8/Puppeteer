-- Translation keeps one model per engine (translate_model for Claude,
-- translate_codex_model for Codex), since a session now translates on its own
-- engine. A user on the Codex translate engine saved a Codex model in
-- translate_model: it moves to translate_codex_model (one already set is kept)
-- and translate_model goes back to Default for Claude. A Claude model left
-- there (an engine switch that skipped the reset) stays a Claude model, and
-- Codex keeps its Default.
INSERT INTO settings (key, value)
SELECT 'translate_codex_model', value FROM settings
 WHERE key = 'translate_model' AND TRIM(value) <> ''
   AND LOWER(TRIM(value)) NOT LIKE 'claude%'
   AND LOWER(TRIM(value)) NOT IN ('opus', 'sonnet', 'haiku')
   AND EXISTS (SELECT 1 FROM settings WHERE key = 'translate_engine' AND LOWER(TRIM(value)) = 'codex')
ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE TRIM(settings.value) = '';

UPDATE settings SET value = ''
 WHERE key = 'translate_model'
   AND LOWER(TRIM(value)) NOT LIKE 'claude%'
   AND LOWER(TRIM(value)) NOT IN ('opus', 'sonnet', 'haiku')
   AND EXISTS (SELECT 1 FROM settings WHERE key = 'translate_engine' AND LOWER(TRIM(value)) = 'codex');
