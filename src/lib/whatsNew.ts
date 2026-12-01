// "What's new" (`app.whats_new`): the release notes bundled with the app and the
// pure decision of what to show at launch (tested in __tests__/whatsNew.test.mjs).
// A launch after an upgrade shows one toast (components/WhatsNewToast.vue); the
// notes themselves are the "What's new" card of Settings › About. Notes ship with
// the build, never fetched, so this works offline and opens no network path.

/** Settings row holding the newest version whose notes were offered. Not in a backup. */
export const SEEN_SETTING_KEY = 'whats_new_seen_version'

export type ChangeKind = 'added' | 'improved' | 'changed' | 'fixed'

/** Badge tone of each kind's tag in the What's new card. */
export const KIND_TONE = {
  added: 'success',
  improved: 'primary',
  changed: 'warning',
  fixed: 'info',
} as const satisfies Record<ChangeKind, string>

export interface ReleaseNote {
  kind: ChangeKind
  en: string
  vi: string
}

export interface Release {
  /**
   * Same string as `version` in tauri.conf.json (no leading `v`). Empty while the
   * release is not cut: the card shows it as the next release and the launch
   * toast never does. Fill it in the commit that bumps the version.
   */
  version: string
  /** `YYYY-MM-DD`. */
  date: string
  items: ReleaseNote[]
}

/**
 * Notes per release, newest first. Add the entry in the commit that bumps the
 * version: a release without one shows no toast. Older releases are not written
 * back (QĐ-11).
 */
export const RELEASES: Release[] = [
  {
    version: '0.1.0',
    date: '2026-12-01',
    items: [
      {
        kind: 'added',
        en: 'Run Claude and Codex from one app, through the CLIs you are already signed in to. No API key needed.',
        vi: 'Chạy Claude và Codex trong một app, qua CLI bạn đã đăng nhập sẵn. Không cần API key.',
      },
      {
        kind: 'added',
        en: 'Conductor splits a goal into worker Sessions that run in parallel, each in its own git worktree if you want.',
        vi: 'Conductor chia một mục tiêu thành các Session con chạy song song, mỗi Session có thể có git worktree riêng.',
      },
      {
        kind: 'added',
        en: 'Board and flags to track Sessions; History also shows CLI sessions started outside the app.',
        vi: 'Board và flag để theo dõi Session; Lịch sử hiện cả các Session CLI chạy ngoài app.',
      },
      {
        kind: 'added',
        en: 'Skills, Rules, MCP servers, agents and slash commands, applied per Project.',
        vi: 'Skill, Rule, MCP server, agent và slash command, áp dụng theo từng Project.',
      },
      {
        kind: 'added',
        en: 'Start runs from GitHub and GitLab issues and PRs, with a PR review inbox.',
        vi: 'Chạy từ issue và PR trên GitHub, GitLab, kèm hộp PR cần review.',
      },
      {
        kind: 'added',
        en: 'Puppeteer checks for a new version each time it opens and installs it when you agree.',
        vi: 'Puppeteer tự kiểm tra bản mới mỗi lần mở và cài khi bạn đồng ý.',
      },
      {
        kind: 'added',
        en: 'Skill changes made by Sessions nobody watches (schedules, Remote Control, Conductor workers) wait in Library › Skills for your approval, with a diff.',
        vi: 'Thay đổi Skill từ các Session không ai theo dõi (lịch chạy, Remote Control, worker của Conductor) sẽ chờ bạn duyệt trong Library › Skills, kèm diff.',
      },
      {
        kind: 'added',
        en: 'Skills an agent writes are checked for hidden characters, commands that send secrets out, and requests to turn permission checks off.',
        vi: 'Skill do agent viết được kiểm tra ký tự ẩn, lệnh gửi secret ra ngoài và yêu cầu tắt kiểm tra quyền.',
      },
      {
        kind: 'added',
        en: 'Auto-compact starts at 400k tokens by default, and Settings accepts a custom limit.',
        vi: 'Auto-compact mặc định bắt đầu ở 400k token, và Settings cho nhập mức tuỳ chọn.',
      },
      {
        kind: 'added',
        en: 'A scheduled or Remote turn with a time limit is asked to wrap up and summarise at 80% of it.',
        vi: 'Lượt chạy theo lịch hoặc từ Remote có giới hạn thời gian sẽ được nhắc kết thúc và tóm tắt khi dùng hết 80% thời gian.',
      },
    ],
  },
]

/** How many notes of each kind a release has, in the order of the card's summary. */
export function kindCounts(release: Release): { kind: ChangeKind; count: number }[] {
  const order: ChangeKind[] = ['added', 'improved', 'changed', 'fixed']
  return order
    .map((kind) => ({ kind, count: release.items.filter((i) => i.kind === kind).length }))
    .filter((c) => c.count > 0)
}

const SEMVER = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/

type Parsed = { core: number[]; pre: string[] }

function parse(version: string): Parsed | null {
  const m = SEMVER.exec(version.trim())
  if (!m) return null
  return { core: [Number(m[1]), Number(m[2]), Number(m[3])], pre: m[4] ? m[4].split('.') : [] }
}

function comparePre(a: string[], b: string[]): number {
  // A release ranks above its pre-releases.
  if (!a.length || !b.length) return Math.sign(b.length - a.length)
  for (let i = 0; i < Math.min(a.length, b.length); i++) {
    const an = /^\d+$/.test(a[i])
    const bn = /^\d+$/.test(b[i])
    if (an && bn) {
      const d = Number(a[i]) - Number(b[i])
      if (d) return Math.sign(d)
    } else if (an !== bn) {
      return an ? -1 : 1
    } else if (a[i] !== b[i]) {
      return a[i] < b[i] ? -1 : 1
    }
  }
  return Math.sign(a.length - b.length)
}

/**
 * Semver precedence like `updates::is_newer` on the Rust side: -1, 0 or 1, or
 * null when either side is not a version. Build metadata (`+…`) never counts.
 */
export function compareVersions(a: string, b: string): number | null {
  const pa = parse(a)
  const pb = parse(b)
  if (!pa || !pb) return null
  for (let i = 0; i < 3; i++) {
    const d = pa.core[i] - pb.core[i]
    if (d) return Math.sign(d)
  }
  return comparePre(pa.pre, pb.pre)
}

/**
 * What to do at launch, given the running version and the stored one:
 * - `notes`: releases after `seen` up to `current`, newest first (empty: no popup);
 * - `markSeen`: the version to store, or null to leave the row as it is.
 *
 * No stored version (first launch with this feature) records `current` without a
 * popup: a fresh install cannot be told from an upgrade here, and a fresh install
 * should open on the app, not on release notes. The stored version only moves
 * up, so going back to an older build and up again never shows a release twice.
 */
export function whatsNewAtLaunch(
  current: string,
  seen: string | null | undefined,
  releases: Release[],
): { notes: Release[]; markSeen: string | null } {
  if (!parse(current)) return { notes: [], markSeen: null }
  if (!seen || !parse(seen)) return { notes: [], markSeen: current }
  if (compareVersions(current, seen)! <= 0) return { notes: [], markSeen: null }
  const notes = releases
    .filter((r) => compareVersions(r.version, seen) === 1 && compareVersions(r.version, current)! <= 0)
    .sort((a, b) => compareVersions(b.version, a.version)!)
  return { notes, markSeen: current }
}

/** The note's text in the UI language (English for anything but Vietnamese). */
export function noteText(note: ReleaseNote, locale: string): string {
  return locale === 'vi' ? note.vi : note.en
}
