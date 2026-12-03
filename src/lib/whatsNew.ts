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
    version: '1.0.0',
    date: '2026-12-03',
    items: [
      {
        kind: 'added',
        en: 'Finished Sessions stay marked unread until you open them, also after a restart. Project tabs show how many are unread, History has an Unread filter with Mark all as read, and the palette can go to the next unread Session.',
        vi: 'Session đã xong giữ dấu chưa đọc cho tới khi bạn mở, kể cả sau khi khởi động lại. Tab Project hiện số Session chưa đọc, History có bộ lọc Session chưa đọc kèm Đánh dấu tất cả đã đọc, và palette có Tới Session chưa đọc kế tiếp.',
      },
      {
        kind: 'added',
        en: 'Sessions can be marked read or unread from the row menu, the header menu or several at once.',
        vi: 'Có thể đánh dấu Session đã đọc hoặc chưa đọc từ menu của dòng, menu đầu trang hoặc chọn nhiều cùng lúc.',
      },
      {
        kind: 'added',
        en: "The right panel lists a Session's subagents: what each is doing, steps, tokens and a Stop button. Click one to see its Prompt, steps and result.",
        vi: 'Panel bên phải liệt kê subagent của Session: mỗi agent đang làm gì, số bước, token và nút Stop. Bấm vào một dòng để xem Prompt, các bước và kết quả.',
      },
      {
        kind: 'added',
        en: "After a turn, Claude's suggested next Prompt shows as a chip. Clicking it puts the text in the composer; it is never sent on its own.",
        vi: 'Sau mỗi lượt, Prompt kế tiếp Claude gợi ý hiện thành một chip. Bấm vào sẽ đưa chữ vào ô soạn, không tự gửi.',
      },
      {
        kind: 'added',
        en: 'Stats has a Storage tab: filter by engine, Project and age, browse what takes space as a tree, and clean only the rows you tick.',
        vi: 'Thống kê có tab Dung lượng: lọc theo engine, Project và độ cũ, xem thứ chiếm chỗ dạng cây, và chỉ dọn những dòng bạn đánh dấu.',
      },
      {
        kind: 'added',
        en: 'Puppeteer keeps the Mac from idle-sleeping while a Session runs (closing the lid still sleeps). It can be turned off in settings.',
        vi: 'Puppeteer giữ máy Mac không tự ngủ khi có Session đang chạy (gập máy vẫn ngủ). Có thể tắt trong cài đặt.',
      },
      {
        kind: 'added',
        en: 'When the disk under a running Session has less than 10 GB free, Puppeteer warns you, at most every 30 minutes.',
        vi: 'Khi ổ đĩa của Session đang chạy còn dưới 10 GB, Puppeteer cảnh báo, tối đa 30 phút một lần.',
      },
      {
        kind: 'added',
        en: 'Check before done can now be turned on for Claude Sessions you watch: after a turn that changed files, Claude runs the checks and reports before it finishes.',
        vi: 'Kiểm trước khi xong giờ bật được cho Session Claude bạn đang xem: lượt có sửa file thì Claude chạy lệnh kiểm và báo kết quả trước khi xong.',
      },
      {
        kind: 'added',
        en: 'The phone app shows the suggested next Prompt and an unread dot. A Session read on the phone is marked read everywhere.',
        vi: 'App trên điện thoại hiện Prompt gợi ý kế tiếp và dấu chưa đọc. Session đọc trên điện thoại được đánh dấu đã đọc ở mọi nơi.',
      },
      {
        kind: 'improved',
        en: "A closed turn block also folds the agent's short notes between tool calls, so it reads as its header and the answer. Copy takes only what shows.",
        vi: 'Khối đóng của một lượt giờ gom cả các ghi chú ngắn của agent giữa các tool call, chỉ còn tiêu đề và câu trả lời. Copy chỉ lấy phần đang hiện.',
      },
      {
        kind: 'improved',
        en: "The agent's checklist and turn progress work again with newer models, and task tool calls show as task cards instead of raw JSON.",
        vi: 'Checklist của agent và tiến độ lượt hoạt động lại với các model mới; tool call về task hiện thành thẻ task thay vì JSON thô.',
      },
      {
        kind: 'improved',
        en: "Every Claude turn gets today's date and the current git state, so a Session opened earlier no longer works from stale info.",
        vi: 'Mỗi lượt Claude được gửi kèm ngày hôm nay và trạng thái git hiện tại, nên Session mở từ hôm trước không còn dựa vào thông tin cũ.',
      },
      {
        kind: 'improved',
        en: 'New Claude Sessions get standing guidance: no hard-wrapped text, Mermaid diagrams the app can draw, and no reporting of results it did not see.',
        vi: 'Session Claude mới có sẵn hướng dẫn: không ngắt dòng cứng, vẽ sơ đồ Mermaid app hiển thị được, và không báo kết quả chưa thấy.',
      },
      {
        kind: 'improved',
        en: 'Lines starting with "> " in a sent Prompt show as quotes.',
        vi: 'Dòng bắt đầu bằng "> " trong Prompt đã gửi hiện thành đoạn trích.',
      },
      {
        kind: 'improved',
        en: "Conductor auto-resume is more reliable: worker reports are no longer lost or sent twice, a stopped Conductor stays stopped, and session_wait returns finished workers' reports.",
        vi: 'Conductor tự chạy tiếp ổn định hơn: báo cáo của worker không còn bị mất hay gửi hai lần, Conductor đã dừng thì giữ nguyên dừng, và session_wait trả luôn báo cáo của worker đã xong.',
      },
      {
        kind: 'changed',
        en: 'The worker panel shows only when a Session has workers. New Sessions start with Settings › Default max workers.',
        vi: 'Panel worker chỉ hiện khi Session có worker. Session mới dùng Settings › Default max workers.',
      },
      {
        kind: 'changed',
        en: 'Clean now removes everything nothing uses, at any age. Rewind snapshots of Sessions still in History stay, and the automatic cleanup keeps its age limit.',
        vi: 'Dọn ngay xoá mọi thứ không còn dùng, bất kể cũ hay mới. Snapshot Rewind của Session còn trong History được giữ; tự dọn vẫn theo số ngày.',
      },
      {
        kind: 'changed',
        en: 'New installs keep their data in `~/.puppeteer`. Existing installs keep using their current folder.',
        vi: 'Bản cài mới lưu dữ liệu trong `~/.puppeteer`. Bản đã cài vẫn dùng thư mục cũ.',
      },
      {
        kind: 'fixed',
        en: 'Clear all sessions no longer trashes pinned, protected or archived Sessions, and keeps their whole Conductor/worker tree.',
        vi: 'Clear all sessions không còn chuyển vào Thùng rác Session đã ghim, được bảo vệ hoặc đã lưu trữ, và giữ nguyên cả cây conductor/worker của chúng.',
      },
      {
        kind: 'fixed',
        en: 'A Session synced from the claude CLI no longer jumps to the top of History when nobody touched it.',
        vi: 'Session đồng bộ từ claude CLI không còn nhảy lên đầu History khi không ai đụng tới.',
      },
      {
        kind: 'fixed',
        en: 'A slash command such as /cost in a resumed Session runs as a command again instead of being sent to the model.',
        vi: 'Slash command như /cost trong Session chạy tiếp lại chạy như lệnh, không bị gửi cho model nữa.',
      },
    ],
  },
  {
    version: '0.2.1',
    date: '2026-12-01',
    items: [
      {
        kind: 'fixed',
        en: 'The Linux AppImage and .deb are available again; 0.2.0 shipped without them.',
        vi: 'Bản Linux (AppImage và .deb) đã có lại; bản 0.2.0 ra mà thiếu hai file này.',
      },
    ],
  },
  {
    version: '0.2.0',
    date: '2026-12-01',
    items: [
      {
        kind: 'added',
        en: 'Settings › MCP has a Suggestions tab: servers found on this machine or in a Project, agent proposals and the library. Importing one shows what will run first.',
        vi: 'Settings › MCP có tab Đề xuất: server tìm thấy trên máy hoặc trong một Project, đề xuất của agent và thư viện. Trước khi nhập, app cho xem thứ sẽ chạy.',
      },
      {
        kind: 'added',
        en: 'Puppeteer asks before closing a file tab, closing a Project tab or leaving a Session when a file has unsaved edits.',
        vi: 'Puppeteer hỏi trước khi đóng tab file, đóng tab Project hoặc rời một Session khi còn file sửa chưa lưu.',
      },
      {
        kind: 'added',
        en: 'Stats can open in its own window.',
        vi: 'Thống kê có thể mở trong cửa sổ riêng.',
      },
      {
        kind: 'added',
        en: 'Middle-click closes a tab.',
        vi: 'Bấm chuột giữa để đóng tab.',
      },
      {
        kind: 'improved',
        en: 'Sessions typed in the claude CLI now show slash commands, `!` shell commands and `#` memory notes as the CLI does. Each slash command starts its own turn and can be found by search.',
        vi: 'Session gõ trong claude CLI giờ hiện slash command, lệnh shell `!` và ghi chú memory `#` như trong CLI. Mỗi slash command mở một lượt riêng và tìm kiếm được.',
      },
      {
        kind: 'improved',
        en: "Each turn folds its steps into one closed block and keeps the agent's text in view. Expand all opens every step and thinking entry.",
        vi: 'Mỗi lượt gom các bước vào một khối đóng, phần chữ của agent vẫn hiện. Expand all mở mọi bước và mọi đoạn thinking.',
      },
      {
        kind: 'improved',
        en: 'Find in a live Session searches the whole log, not only what is loaded. Jumping to an earlier Prompt keeps the newer messages, so you can scroll back down.',
        vi: 'Tìm trong Session đang chạy giờ tìm cả log, không chỉ phần đã tải. Nhảy tới Prompt cũ vẫn giữ các tin mới hơn nên cuộn xuống tiếp được.',
      },
      {
        kind: 'improved',
        en: 'Long Quote notes are kept whole. Sent Quote cards show two lines with Show more, and their text can be selected.',
        vi: 'Ghi chú Quote dài được giữ đủ. Thẻ Quote đã gửi hiện hai dòng kèm Xem thêm, và chọn được chữ bên trong.',
      },
      {
        kind: 'improved',
        en: 'A Session blocked from an MCP server shows the fix for that server. An imported server is on app-wide, and a changed source can be synced from the managed server.',
        vi: 'Session bị chặn một MCP server sẽ hiện cách sửa cho đúng server đó. Server vừa nhập được bật cho toàn app, và nguồn đã đổi có thể đồng bộ ngay trên server đang quản lý.',
      },
      {
        kind: 'improved',
        en: 'Accounts, MCP servers, response styles and the model list changed in one window show up in every window.',
        vi: 'Tài khoản, MCP server, response style và danh sách model đổi ở một cửa sổ sẽ cập nhật ở mọi cửa sổ.',
      },
      {
        kind: 'improved',
        en: 'Settings › About shows the last check time with a Check button, the update switch and a link to the repository.',
        vi: 'Settings › About hiện lần kiểm tra gần nhất cùng nút Kiểm tra, công tắc cập nhật và link tới repository.',
      },
      {
        kind: 'improved',
        en: 'The file viewer, Skill editor and Session tabs follow the UI text size.',
        vi: 'Trình xem file, trình sửa Skill và tab Session theo cỡ chữ của giao diện.',
      },
      {
        kind: 'changed',
        en: 'Dates show as day/month/year everywhere, in English and Vietnamese.',
        vi: 'Ngày hiển thị dạng ngày/tháng/năm ở mọi nơi, cả tiếng Anh lẫn tiếng Việt.',
      },
      {
        kind: 'changed',
        en: 'Expand all and fold all now act once, on the turns shown at the moment.',
        vi: 'Expand all và fold all giờ chỉ áp dụng một lần, cho các lượt đang hiện lúc bấm.',
      },
      {
        kind: 'fixed',
        en: 'A queued message is sent when you come back to a Session whose turn ended while you were away, and keeps going after an account switch. A restart no longer sends it by itself.',
        vi: 'Tin trong Queue sẽ được gửi khi bạn quay lại Session đã xong lượt lúc bạn đi vắng, và vẫn chạy tiếp sau khi đổi tài khoản. Khởi động lại app không còn tự gửi.',
      },
      {
        kind: 'fixed',
        en: 'A Session moves to the top of the list when it starts a turn, and the other rows stay put.',
        vi: 'Session lên đầu danh sách khi bắt đầu một lượt, các dòng khác giữ nguyên chỗ.',
      },
      {
        kind: 'fixed',
        en: 'The Stats and Projects links in the Settings and Gantt windows open the page again.',
        vi: 'Link Thống kê và Projects trong cửa sổ Settings và Gantt mở được trang trở lại.',
      },
      {
        kind: 'fixed',
        en: 'Copy MD keeps the quotes and brackets at the edges of a selection.',
        vi: 'Copy MD giữ dấu nháy và dấu ngoặc ở hai đầu vùng chọn.',
      },
    ],
  },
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
