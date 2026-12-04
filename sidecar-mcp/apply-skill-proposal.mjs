#!/usr/bin/env node
// Apply one skill or rule proposal (lib/skill-proposals.mjs) — run by the app when the
// user approves it under Library › Skills or Library › Rules (`skill_proposal_approve`),
// so an approved change goes through the same store write as a watched turn's.
//
// Usage: PUPPETEER_DB_PATH=<data.db> node apply-skill-proposal.mjs <proposal id>
// Prints one JSON line: {"ok":true,"kind":…,"action":…,"skill_id":…} or
// {"ok":false,"error":…} (exit 1). Nothing else goes to stdout.

import { applySkillProposal } from './lib/skill-proposals.mjs';

try {
  const out = applySkillProposal(process.argv[2]);
  process.stdout.write(`${JSON.stringify({ ok: true, ...out })}\n`);
} catch (e) {
  process.stdout.write(`${JSON.stringify({ ok: false, error: e && e.message ? e.message : String(e) })}\n`);
  process.exitCode = 1;
}
