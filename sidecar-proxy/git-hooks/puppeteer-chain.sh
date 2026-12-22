# Puppeteer per-run git hooks. A run's git has `core.hooksPath` pointing at this
# directory (GIT_CONFIG_* env, `wire_git_config` in commands/runs/start_wiring.rs),
# which hides the repo's own hooks from git. Every hook here is the same 3-line
# wrapper sourcing this file, which:
#   1. for prepare-commit-msg / commit-msg / pre-push, runs the AI-trace check
#      (`../puppeteer-git-hook.mjs`; skipped for a message with no AI word, see
#      AI_WORDS); a refusal stops here with its exit code;
#   2. runs the hook git would have run without Puppeteer (the repo's
#      `core.hooksPath`, else `<common git dir>/hooks`) with the same args and
#      stdin, keeping its exit code. No such hook: exit 0. Skipped when
#      PUPPETEER_GIT_HOOKS_OWN_ONLY is set.
# Hooks git fires often (reference-transaction, post-index-change) only take
# step 2: sh plus one `git`, never `node`.
# Not a hook name, so git never runs this file itself. Plain POSIX sh: Git for
# Windows runs it with its own sh. Every path is quoted (spaces).
#
# Known limit, accepted: in a run, `git rev-parse --git-path hooks` names this
# bundled directory, so a hook installer run there that writes where git
# looks (lefthook / simple-git-hooks style; assumed, not checked) would write
# into the app's files and change the hooks of later runs; `pre-commit install` refuses because
# core.hooksPath is set. Installing hooks is a setup step for the repo's owner,
# outside a run; a husky-style `git config core.hooksPath` only changes the repo
# config, which step 2 reads. A per-run copy of this directory is the follow-up
# if a real case shows up.

# Parameter expansion, not basename / dirname: every hook git fires pays for
# each process this file starts.
name=${0##*/}
case $0 in */*) self_dir=${0%/*} ;; *) self_dir=. ;; esac
here=$(CDPATH= cd -- "$self_dir" && pwd -P)

# Every AI trace the detector (`../ai-trace.mjs`) catches holds one of these
# (a name, an address part, the robot emoji, or "AI" as a word); a test keeps
# them in step. A message with none of them skips node: rebase and cherry-pick
# run the message hooks once per commit. grep runs with LC_ALL=C: bytes, `-i`
# for ASCII only, the same on every grep and locale. The detector's Unicode
# case folding also reads `ſ` (long s) as s, so `ſ` is listed as its own bytes
# (a Kelvin sign would need the same if a word here ever held a k).
AI_WORDS='claude|anthropic|codex|openai|chatgpt|gpt|copilot|gemini|cursor|aider|devin|windsurf|codeium|tabnine|🤖|ſ|(^|[^a-z])ai([^a-z]|$)'

check=
case $name in
pre-push) check=1 ;;
prepare-commit-msg|commit-msg)
  # grep: 0 = a word found, 1 = none, 2 = unreadable (node then fails closed).
  LC_ALL=C grep -qiE "$AI_WORDS" "$1" </dev/null 2>/dev/null
  [ $? -ne 1 ] && check=1
  ;;
esac

if [ -n "$check" ]; then
  if ! command -v node >/dev/null 2>&1; then
    echo "puppeteer: node not found on PATH, so the AI-trace check for $name cannot run (fail-closed)" >&2
    exit 1
  fi
  if [ "$name" = pre-push ]; then
    # The refs come once on stdin: keep them for the repo's hook too.
    input=$(cat)
    printf '%s\n' "$input" | node "$here/../puppeteer-git-hook.mjs" "$name" "$@" || exit $?
  else
    node "$here/../puppeteer-git-hook.mjs" "$name" "$@" || exit $?
  fi
fi

# Set by the GitHub MCP git tool (sidecar-codex/github-broker-git.mjs), which
# runs git outside Codex's sandbox: there only the check above may run, never a
# hook from the working tree the sandboxed agent can write.
[ -n "$PUPPETEER_GIT_HOOKS_OWN_ONLY" ] && exit 0

# The repo's hook dir as git sees it without the run's GIT_CONFIG_* entries
# (`~` expanded; a relative core.hooksPath comes back relative to this cwd,
# where git runs hooks). PUPPETEER_GIT_CONFIG_BASE = the GIT_CONFIG_* entries
# the app itself was started with (kept, numbered before the run's); the count
# is for this one command only.
dir=$(GIT_CONFIG_COUNT="${PUPPETEER_GIT_CONFIG_BASE:-0}" git rev-parse --git-path hooks </dev/null 2>/dev/null) || {
  echo "puppeteer: cannot find the repository's own $name hook; it was not run" >&2
  exit 0
}
real=$(CDPATH= cd -- "$dir" 2>/dev/null && pwd -P) || exit 0
# The repo (or the user's global config) points at this very directory.
[ "$real" = "$here" ] && exit 0

orig="$dir/$name"
run_orig() {
  if [ "$name" = pre-push ]; then
    if [ -n "$input" ]; then
      printf '%s\n' "$input" | "$@"
    else
      "$@" </dev/null
    fi
    exit $?
  fi
  exec "$@"
}
if [ -f "$orig" ] && [ -x "$orig" ]; then
  run_orig "$orig" "$@"
fi
if [ -f "$orig" ] || [ -f "$orig.exe" ]; then
  # Git for Windows runs a hook without an exec bit, and `<name>.exe` too.
  case $(uname -s 2>/dev/null) in
  MINGW*|MSYS*|CYGWIN*)
    [ -f "$orig" ] && run_orig "$orig" "$@"
    run_orig "$orig.exe" "$@"
    ;;
  esac
fi
exit 0
