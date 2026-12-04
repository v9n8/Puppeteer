-- Rule writes of a turn nobody watches become proposals too (sidecar-mcp/lib/skill-proposals.mjs):
-- rules_create / rules_update / rules_delete park the call in `skill_proposals`, the same
-- queue (and the same cap of 10) as skill changes; the user approves or rejects it under
-- Library › Rules › Pending approval. The table and column names stay as 0039 made them.
--   kind      skill | rule ('skill' for every row 0039 created)
--   skill_id  the skill or rule the change targets (NULL for create)
--   path      always NULL for a rule
-- Actions for a rule: create | update | delete.
ALTER TABLE skill_proposals ADD COLUMN kind TEXT NOT NULL DEFAULT 'skill';
