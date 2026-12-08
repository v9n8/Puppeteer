-- AU-51: the permission mode a Codex run's thread last ran a turn in ('plan', 'default', ...), so a resume
-- out of Plan ends codex's Plan template (PUPPETEER_CODEX_RESUMED_FROM_PLAN) after an app restart too.
-- Written by `runs::codex_ran_mode` only when it changes. NULL: not known (a run from before it, or a Claude
-- run): no flag, the behaviour until now.
ALTER TABLE runs ADD COLUMN codex_ran_mode TEXT;
