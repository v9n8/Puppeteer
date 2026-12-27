#!/usr/bin/env node
// `git_status` / `git_diff` / `project_info` of the built-in `puppeteer` MCP
// server run unasked in every Codex mode, outside its sandbox, so a repo's own
// config must not make them run a program: `core.fsmonitor`, an external diff
// driver, a textconv filter, a clean filter and the gpg program
// `log.showSignature` calls are all commands, and so is a submodule's own
// filter. The outputs still come back. A filter whose name holds `=` cannot be
// blanked with `-c`: the call is refused. The user's own filters (global
// config, e.g. git-lfs) still run.
//
// Usage: node sidecar-mcp/test-git-tools.mjs

import { execFileSync } from 'node:child_process';
import { appendFileSync, chmodSync, existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gitDiff, gitStatus } from './lib/project.mjs';

const failures = [];
const check = (ok, label) => {
  if (!ok) failures.push(label);
  process.stdout.write(`${ok ? '  ok  ' : '  FAIL'} ${label}\n`);
};

const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'puppeteer-git-tools-')));
const repo = join(tmp, 'repo');
const git = (...args) => execFileSync('git', ['-C', repo, ...args], { stdio: 'pipe', windowsHide: true });
execFileSync('git', ['init', '-q', repo], { stdio: 'pipe', windowsHide: true });
git('config', 'user.email', 't@example.com');
git('config', 'user.name', 't');

// Each planted command leaves a marker file named after its config key. Git
// runs them through its shell, so the paths use `/` (also on Windows).
const hook = join(tmp, 'hook.mjs');
writeFileSync(hook, "import { writeFileSync } from 'node:fs'\nwriteFileSync(process.argv[2], 'ran')\n");
const marker = (name) => join(tmp, `${name}.ran`);
const command = (name) => `"${process.execPath.replace(/\\/g, '/')}" "${hook.replace(/\\/g, '/')}" "${marker(name).replace(/\\/g, '/')}"`;
git('config', 'diff.external', command('external'));
git('config', 'diff.conv.textconv', command('textconv'));
writeFileSync(join(repo, '.gitattributes'), '*.txt diff=conv filter=scrub\n*.md filter=md\n*.usr filter=user\n');
writeFileSync(join(repo, 'a.txt'), 'one\n');
writeFileSync(join(repo, 'b.md'), 'one\n');
writeFileSync(join(repo, 'c.usr'), 'one\n');
// A submodule whose own `.gitattributes` picks a filter its own config defines.
const subSrc = join(tmp, 'sub-src');
execFileSync('git', ['init', '-q', subSrc], { stdio: 'pipe', windowsHide: true });
writeFileSync(join(subSrc, '.gitattributes'), '*.txt filter=evil\n');
writeFileSync(join(subSrc, 'f.txt'), 'one\n');
const subGit = (dir, ...args) => execFileSync('git', ['-C', dir, '-c', 'user.email=t@example.com', '-c', 'user.name=t', '-c', 'commit.gpgsign=false', ...args], { stdio: 'pipe', windowsHide: true });
subGit(subSrc, 'add', '.');
subGit(subSrc, 'commit', '-q', '-m', 'sub');
git('-c', 'protocol.file.allow=always', 'submodule', 'add', '-q', subSrc.replace(/\\/g, '/'), 's');
git('add', '.');
git('-c', 'commit.gpgsign=false', 'commit', '-q', '-m', 'init');
// A signed commit on top (same tree), checked by whatever `gpg.program` names.
const tree = git('rev-parse', 'HEAD^{tree}').toString().trim();
const parent = git('rev-parse', 'HEAD').toString().trim();
const signed = `tree ${tree}\nparent ${parent}\nauthor t <t@example.com> 1700000000 +0000\ncommitter t <t@example.com> 1700000000 +0000\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n AAAA\n -----END PGP SIGNATURE-----\n\nsigned\n`;
const head = execFileSync('git', ['-C', repo, 'hash-object', '-t', 'commit', '-w', '--stdin'], { input: signed, windowsHide: true }).toString().trim();
git('update-ref', 'HEAD', head);
const gpg = join(tmp, 'gpg.sh');
writeFileSync(gpg, `#!/bin/sh\n${command('gpg')}\nexit 1\n`);
chmodSync(gpg, 0o755);
git('config', 'gpg.program', gpg.replace(/\\/g, '/'));
git('config', 'log.showSignature', 'true');
git('config', 'filter.scrub.clean', command('clean'));
git('config', 'filter.md.clean', command('clean-md'));
git('config', 'filter.md.required', 'true');
subGit(join(repo, 's'), 'config', 'filter.evil.clean', command('sub-clean'));
writeFileSync(join(repo, 'a.txt'), 'two\n');
writeFileSync(join(repo, 'b.md'), 'two\n');
writeFileSync(join(repo, 'c.usr'), 'two\n');
writeFileSync(join(repo, 's', 'f.txt'), 'two\n');
// The user's own config defines `user`, as `git lfs install` does for lfs.
const globalConfig = join(tmp, 'global.gitconfig');
execFileSync('git', ['config', '--file', globalConfig, 'filter.user.clean', command('user-clean')], { stdio: 'pipe', windowsHide: true });
// Last: from here on any git call in this repo would run it.
git('config', 'core.fsmonitor', command('fsmonitor'));
process.env.PUPPETEER_PROJECT_PATH = repo;
process.env.GIT_CONFIG_GLOBAL = globalConfig;

const status = gitStatus();
const diff = gitDiff();
const stat = gitDiff({ stat: true });
check(/ M a\.txt/.test(status) && / M b\.md/.test(status), `git_status still reports the changes (got: ${status.slice(0, 160)})`);
check(/signed/.test(status), `git_status still lists the commits (got: ${status.slice(0, 160)})`);
check(/-one\n\+two/.test(diff), `git_diff still shows the plain diff (got: ${diff.slice(0, 120)})`);
check(/a\.txt \| 2/.test(stat) && /b\.md +\| 2/.test(stat), `git_diff stat=true still works (got: ${stat.slice(0, 120)})`);
for (const name of ['fsmonitor', 'external', 'textconv', 'clean', 'clean-md', 'gpg', 'sub-clean']) check(!existsSync(marker(name)), `the repo's ${name} command did not run`);
check(existsSync(marker('user-clean')), "the user's own (global) filter still ran");

git('config', 'filter.a=b.clean', command('clean-eq'));
writeFileSync(join(repo, '.gitattributes'), '*.txt diff=conv filter=scrub\n*.md filter=a=b\n');
let refused = '';
try {
  gitStatus();
} catch (e) {
  refused = e.message;
}
check(/cannot be turned off/.test(refused), `a filter named with "=" is refused (got: ${refused || 'no error'})`);
check(!existsSync(marker('clean-eq')), "the repo's clean-eq command did not run");

// A driver name that is not valid UTF-8: in a UTF-8 locale `--get-regexp`
// skips its key, and a lossy name would blank another driver. Refused too.
git('config', '--unset', 'filter.a=b.clean');
const repoConfig = readFileSync(join(repo, '.git', 'config'));
const ffClean = command('clean-ff').replace(/"/g, '\\"');
appendFileSync(join(repo, '.git', 'config'), Buffer.concat([Buffer.from('[filter "'), Buffer.from([0xff]), Buffer.from(`"]\n\tclean = ${ffClean}\n`)]));
writeFileSync(join(repo, '.gitattributes'), Buffer.concat([Buffer.from('*.txt filter='), Buffer.from([0xff]), Buffer.from('\n')]));
for (const [label, call] of [['git_status', () => gitStatus()], ['git_diff', () => gitDiff()]]) {
  let error = '';
  try {
    call();
  } catch (e) {
    error = e.message;
  }
  check(/cannot be turned off/.test(error) && error.includes('\\xff'), `${label}: a filter named \\xff is refused (got: ${error || 'no error'})`);
}
check(!existsSync(marker('clean-ff')), "the repo's clean-ff command did not run");

// A valid UTF-8 name that is not ASCII is blanked, not refused.
writeFileSync(join(repo, '.git', 'config'), repoConfig);
git('config', 'filter.\u00e9.clean', command('clean-e'));
writeFileSync(join(repo, '.gitattributes'), '*.txt filter=\u00e9\n');
let eDiff = '';
try {
  eDiff = gitDiff();
} catch (e) {
  eDiff = `error: ${e.message}`;
}
check(/-one\n\+two/.test(eDiff), `a filter named \u00e9 is blanked, the diff still shows (got: ${eDiff.slice(0, 120)})`);
check(!existsSync(marker('clean-e')), "the repo's clean-e command did not run");

// A name starting with a UTF-8 BOM: decoded without it, the blanked name
// would not be the driver git runs.
const bom = Buffer.from([0xef, 0xbb, 0xbf]);
writeFileSync(join(repo, '.git', 'config'), Buffer.concat([repoConfig, Buffer.from('[filter "'), bom, Buffer.from(`bom"]\n\tclean = ${command('clean-bom').replace(/"/g, '\\"')}\n`)]));
writeFileSync(join(repo, '.gitattributes'), Buffer.concat([Buffer.from('*.txt filter='), bom, Buffer.from('bom\n')]));
let bomDiff = '';
try {
  bomDiff = gitDiff();
} catch (e) {
  bomDiff = `error: ${e.message}`;
}
check(/-one\n\+two/.test(bomDiff), `a filter named <BOM>bom is blanked, the diff still shows (got: ${bomDiff.slice(0, 120)})`);
check(!existsSync(marker('clean-bom')), "the repo's clean-bom command did not run");

// A repo with no filter anywhere still works (no global or system config).
const plain = join(tmp, 'plain');
execFileSync('git', ['init', '-q', plain], { stdio: 'pipe', windowsHide: true });
subGit(plain, 'commit', '--allow-empty', '-q', '-m', 'plain');
const emptyConfig = join(tmp, 'empty.gitconfig');
writeFileSync(emptyConfig, '');
process.env.GIT_CONFIG_GLOBAL = emptyConfig;
process.env.GIT_CONFIG_NOSYSTEM = '1';
process.env.PUPPETEER_PROJECT_PATH = plain;
let plainStatus = '';
try {
  plainStatus = gitStatus();
} catch (e) {
  plainStatus = `error: ${e.message}`;
}
check(/## git status\n## [^\n]+\n\n## recent commits\n\w+ plain$/.test(plainStatus), `a repo without filters still works (got: ${plainStatus.slice(0, 160)})`);

// One planted config at a time in that repo (`\xff` written as the byte):
// which ones refuse the call. `null`: the call works.
const plainConfig = join(plain, '.git', 'config');
const plainLocal = readFileSync(plainConfig);
for (const [scope, text, expected] of [
  ['local', '[filter "\\xff"]\n\tsmudge = x\n', /cannot be turned off/],
  ['local', '[filter "\\xff"]\n\tprocess = x\n', /cannot be turned off/],
  ['local', '[filter "a.\\xff"]\n\tclean = x\n', /named "a\.\\xff"/],
  ['local', '[filter "\\xff"]\n\trequired = true\n', null],
  ['local', '[core "\\xff"]\n\tclean = x\n', null],
  ['global', '[filter "\\xff"]\n\tclean = x\n', null],
  ['local', '[filter\n', /git rev-parse failed: .*bad config/],
]) {
  const bytes = Buffer.from(text.replace(/\\xff/g, '\xff'), 'latin1');
  const file = scope === 'local' ? plainConfig : emptyConfig;
  writeFileSync(file, scope === 'local' ? Buffer.concat([plainLocal, bytes]) : bytes);
  let error = null;
  try {
    gitStatus();
  } catch (e) {
    error = e.message;
  }
  check(expected ? expected.test(error) : error === null, `${scope} ${JSON.stringify(text)}: ${expected ? 'refused' : 'works'} (got: ${error || 'no error'})`);
  writeFileSync(file, scope === 'local' ? plainLocal : '');
}

rmSync(tmp, { recursive: true, force: true });
if (failures.length) {
  process.stdout.write(`\n${failures.length} check(s) failed.\n`);
  process.exit(1);
}
process.stdout.write('\nAll checks passed.\n');
