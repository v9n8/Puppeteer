#!/usr/bin/env node
// Where the built-in `puppeteer` MCP server reads a run's log (lib/transcript.mjs):
// in the runs folder the app names in PUPPETEER_RUNS_DIR, else in the project's
// `.puppeteer/runs`, and never in the other place. Temp folders only, no network.
//
// Usage: node sidecar-mcp/test-transcript.mjs

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { readRunTranscript, runLogPath } from './lib/transcript.mjs';

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

const base = mkdtempSync(join(tmpdir(), 'puppeteer-transcript-'));
const write = (file, text) => {
  mkdirSync(join(file, '..'), { recursive: true });
  writeFileSync(file, text);
};
const line = (text) => `${JSON.stringify({ type: 'user', message: { role: 'user', content: text } })}\n`;

try {
  const project = join(base, 'proj');
  const runs = join(base, 'home', '.puppeteer-dev', 'runs');
  const run = { id: 'r1', transcript_path: null };
  const projectLog = join(project, '.puppeteer', 'runs', 'r1.log');
  const homeLog = join(runs, 'r1.log');

  check(runLogPath(run, project, { PUPPETEER_RUNS_DIR: runs }) === homeLog, 'the env folder names the log');
  check(runLogPath(run, project, {}) === projectLog, 'no env: the project\'s .puppeteer/runs, as before');
  check(runLogPath(run, project, { PUPPETEER_RUNS_DIR: 'runs' }) === projectLog, 'a relative env folder is ignored');
  check(runLogPath(run, null, {}) === null, 'no env, no project: no log');

  write(projectLog, line('from the project'));
  write(homeLog, line('from the home root'));
  const fromHome = readRunTranscript(run, project, { PUPPETEER_RUNS_DIR: runs });
  check(fromHome?.source === homeLog && fromHome.messages[0].text === 'from the home root', 'env: reads <runs>/<id>.log');
  const fromProject = readRunTranscript(run, project, {});
  check(fromProject?.source === projectLog && fromProject.messages[0].text === 'from the project', 'no env: reads the project\'s log');

  // Each place alone: the other layout's file is not read.
  rmSync(homeLog);
  check(readRunTranscript(run, project, { PUPPETEER_RUNS_DIR: runs }) === null, 'env: a log only in the project is not read');
  write(homeLog, line('from the home root'));
  rmSync(projectLog);
  check(readRunTranscript(run, project, {}) === null, 'no env: a log only in the home root is not read');

  // The cached transcript still comes after the run log.
  const transcript = join(base, 'claude', 's1.jsonl');
  write(transcript, line('from the transcript'));
  const viaTranscript = readRunTranscript({ id: 'r2', transcript_path: transcript }, project, { PUPPETEER_RUNS_DIR: runs });
  check(viaTranscript?.source === transcript, 'no run log: the cached transcript');
} finally {
  rmSync(base, { recursive: true, force: true });
}

if (failures.length) {
  process.stdout.write(`\n${failures.length} failed\n`);
  process.exit(1);
}
process.stdout.write('\nall passed\n');
