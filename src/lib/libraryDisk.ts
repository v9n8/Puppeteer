// Library screen (UX-54): the skills, rules, commands and agents the CLIs read,
// straight from the disk (commands/library_disk.rs). The file is the item; a
// scan returns each one's `path`, which every other command takes back with
// the selected library (`LibraryLocation`: engine, scope, project) — the
// backend refuses a path of any other library. Each library adds its Memory
// file (CLAUDE.md / AGENTS.md, UX-55), read and written through memory_*
// (commands/memory.rs): that file may not exist yet.
// Pure helpers of LibraryView.vue and components/library/.
import { haystack, matchesSearch, type RowGroup } from './listGroups.ts'
import type { MemoryFile, MemoryKind } from './memoryFiles.ts'
import type { ConfigItemKind } from './libraryConfig.ts'

export const CMD_LIBRARY_SCAN = 'library_scan'
export const CMD_LIBRARY_READ = 'library_read'
export const CMD_LIBRARY_WRITE = 'library_write'
export const CMD_LIBRARY_DELETE = 'library_delete'
export const CMD_LIBRARY_DUPLICATE = 'library_duplicate_to_global'
/** V3-50: a new item from a template. */
export const CMD_LIBRARY_CREATE = 'library_create'
/** UX-58: turning Puppeteer's links into files. */
export const CMD_LIBRARY_MATERIALIZE_PREVIEW = 'library_materialize_preview'
export const CMD_LIBRARY_MATERIALIZE = 'library_materialize'

export type LibraryScope = 'global' | 'project'
export type LibraryEngine = 'claude' | 'codex'
export const LIBRARY_ENGINES: readonly LibraryEngine[] = ['claude', 'codex']
export type DiskItemKind = 'skill' | 'rule' | 'command' | 'agent'
/** `memory`: the library's CLAUDE.md / AGENTS.md, made here by `memoryItem` (not from `library_scan`). */
export type FileItemKind = DiskItemKind | 'memory'
/** `hook` / `plugin`: Claude Code's settings, not files (lib/libraryConfig). */
export type LibraryItemKind = FileItemKind | ConfigItemKind
/** Display order of the list's groups. */
export const DISK_ITEM_KINDS: readonly DiskItemKind[] = ['skill', 'rule', 'command', 'agent']

/** `git_tracked`: an edit ends up in a commit. `puppeteer_link`: an edit changes every project using it. */
export type DiskItemStatus = 'file' | 'git_tracked' | 'puppeteer_link' | 'symlink'

/** What `library_scan` returns per item (and `memoryItem` for a memory file). */
export interface DiskItem {
  kind: FileItemKind
  engine: LibraryEngine
  scope: LibraryScope
  name: string
  /** The file to open (a skill's `SKILL.md`): the id every other command takes. */
  path: string
  /** What a delete removes: the skill's folder, or the file. */
  entry: string
  description: string
  mtime: number | null
  hash: string | null
  status: DiskItemStatus
  link_target: string | null
  /** Why it can't be opened (a link out of the project, not UTF-8, too large). */
  error: string | null
  /** Memory only: the file isn't there yet; a save creates it. */
  missing?: boolean
  /** Memory only: the other engine's file of this scope is this one's owner (edited there). */
  alias_of?: string | null
  /** Memory only: the other engine reads this very file as its own. */
  shared_with?: string | null
  /** Memory only: a link into another project's or engine's library (read-only here). */
  linked_into?: string | null
  /** Opens, but its engine would not load it as is (an invalid Codex agent). */
  warning?: string | null
  /** A Claude agent's frontmatter `model:`, when it has one. */
  model?: string | null
  /** Settings › Model has `model` off: the CLI still runs the agent on it. */
  model_off?: boolean
}

/** The selected library: what every library command takes besides a path. */
export interface LibraryLocation {
  scope: LibraryScope
  engine: LibraryEngine
  projectId: string | null
  codexAccountId?: string | null
}

/** The selected library as command arguments. */
export function locationArgs(loc: LibraryLocation) {
  return {
    scope: loc.scope, engine: loc.engine, projectId: loc.scope === 'project' ? loc.projectId : null,
    ...(loc.scope === 'global' && loc.engine === 'codex' && loc.codexAccountId && loc.codexAccountId !== 'host' ? { codexAccountId: loc.codexAccountId } : {}),
  }
}

/** What `library_read` / `library_write` return. */
export interface DiskFile {
  path: string
  link_target: string | null
  content: string
  size: number
  hash: string
}

/** Error prefix of a save refused because the file changed on disk since it was read. */
export const LIBRARY_CONFLICT = 'library_conflict'
/** Error prefix of a duplicate refused because Global already has that name. */
export const LIBRARY_EXISTS = 'library_exists'

export function isLibraryConflict(err: unknown): boolean {
  return String(err).startsWith(LIBRARY_CONFLICT)
}

export function isLibraryExists(err: unknown): boolean {
  return String(err).startsWith(LIBRARY_EXISTS)
}

/** A list row: ListDetailSidebar keys rows by `id`. */
export interface DiskRow {
  id: string
  item: DiskItem
}

/**
 * One group per kind, in `kinds` order, rows by name. Every kind keeps its
 * group (count 0 included) so they are always there; while searching, only
 * the groups with a match are kept.
 */
export function kindGroups(
  items: readonly DiskItem[],
  search: string,
  labelOf: (kind: LibraryItemKind) => string,
  kinds: readonly LibraryItemKind[] = DISK_ITEM_KINDS,
): RowGroup<DiskRow>[] {
  const searching = search.trim() !== ''
  const shown = items.filter((i) => matchesSearch(haystack(i.name, i.description), search))
  return kinds.map((kind) => ({
    key: kind,
    label: labelOf(kind),
    rows: shown
      .filter((i) => i.kind === kind)
      .sort((a, b) => a.name.localeCompare(b.name) || a.engine.localeCompare(b.engine))
      .map((item) => ({ id: item.path, item })),
  })).filter((g) => !searching || g.rows.length > 0)
}

const MEMORY_FILES: Record<MemoryKind, { engine: LibraryEngine; scope: LibraryScope; name: string; global?: string }> = {
  user: { engine: 'claude', scope: 'global', name: 'CLAUDE.md', global: '~/.claude/CLAUDE.md' },
  codex_user: { engine: 'codex', scope: 'global', name: 'AGENTS.md', global: '~/.codex/AGENTS.md' },
  project_claude: { engine: 'claude', scope: 'project', name: 'CLAUDE.md' },
  project_agents: { engine: 'codex', scope: 'project', name: 'AGENTS.md' },
}

/** The memory file of an engine in a scope: one per library. */
export function memoryKindFor(engine: LibraryEngine, scope: LibraryScope): MemoryKind {
  if (scope === 'global') return engine === 'claude' ? 'user' : 'codex_user'
  return engine === 'claude' ? 'project_claude' : 'project_agents'
}

/**
 * The Memory row of a library's file, from what `memory_read` returned (or
 * why it failed). `root` is the project's folder, for the path of a project
 * file that couldn't be read.
 */
export function memoryItem(kind: MemoryKind, root: string, read: MemoryFile | string): DiskItem {
  const { engine, scope, name, global } = MEMORY_FILES[kind]
  const file = typeof read === 'string' ? null : read
  const path = file?.path ?? global ?? `${root.replace(/[\\/]+$/, '')}/${name}`
  return {
    kind: 'memory',
    engine,
    scope,
    name,
    path,
    entry: path,
    description: '',
    mtime: null,
    hash: file?.hash ?? null,
    status: file?.link_target ? 'symlink' : 'file',
    link_target: file?.link_target ?? null,
    error: typeof read === 'string' ? read : null,
    missing: !!file && !file.exists,
    alias_of: file?.alias_of ?? null,
    shared_with: file?.shared_with ?? null,
    linked_into: file?.linked_into ?? null,
  }
}

/** The memory kind of a Memory row: its engine and scope name the file. */
export function memoryKindOf(item: Pick<DiskItem, 'engine' | 'scope'>): MemoryKind {
  return memoryKindFor(item.engine, item.scope)
}

/** Whether a save of `item` needs a rescan: a Claude agent's `model:` decides its model-off flag. */
export function rescansAfterSave(item: Pick<DiskItem, 'kind' | 'engine'>): boolean {
  return item.kind === 'agent' && item.engine === 'claude'
}

/** A delete removes the link, not what it points at; a file or skill folder goes to the trash. */
export function deletesLink(item: Pick<DiskItem, 'status'>): boolean {
  return item.status === 'puppeteer_link' || item.status === 'symlink'
}

/** Where the screen is, as the URL query keeps it (`?scope=project&project=<id>&engine=codex&path=<file>`). */
export interface LibraryPlace extends LibraryLocation {
  path: string | null
}

/** A registered project, as far as a link needs it. */
export interface PlaceProject {
  id: string
  path: string
}

/**
 * The engine an item path or config row id belongs to, when it says: Codex's
 * folders and AGENTS.md, a Codex config row, else Claude's folders and
 * CLAUDE.md; null when the path doesn't tell.
 */
export function pathEngine(path: string, inferGenericSkill = true): LibraryEngine | null {
  const p = path.replace(/\\/g, '/')
  if (p.startsWith('codex-')) return 'codex'
  if (!isAbsolute(p)) return 'claude'
  // Whole item shapes, Claude's and Codex's own folders first: a Claude skill named `prompts` or
  // a project folder named `agents` is no Codex-home item.
  if (/\/\.claude\/(skills\/[^/]+\/SKILL\.md|(rules|commands|agents)\/[^/]+\.md)$|\/CLAUDE\.md$/.test(p)) return 'claude'
  if (/\/\.agents\/skills\/[^/]+\/SKILL\.md$|\/\.codex\/prompts\/[^/]+\.md$|\/\.codex\/agents\/[^/]+\.toml$|\/AGENTS(?:\.override)?\.md$/.test(p)) return 'codex'
  // A `CODEX_HOME` elsewhere: its prompts and TOML agents.
  if (inferGenericSkill && /\/skills\/[^/]+\/SKILL\.md$/.test(p)) return 'codex'
  if (/\/rules\/[^/]+\.rules$/.test(p)) return 'codex'
  if (/\/prompts\/[^/]+\.md$|\/agents\/[^/]+\.toml$/.test(p) && !/\/SKILL\.md$/.test(p)) return 'codex'
  return null
}

/** A POSIX or Windows drive absolute path (slashes normalized). */
function isAbsolute(p: string): boolean {
  return p.startsWith('/') || /^[A-Za-z]:\//.test(p)
}

/** The registered project whose folder holds `path` (the deepest one), if any. */
function pathProject(path: string, projects: readonly PlaceProject[]): string | null {
  const p = path.replace(/\\/g, '/')
  let best: PlaceProject | null = null
  for (const project of projects) {
    const root = project.path.replace(/\\/g, '/').replace(/\/+$/, '')
    if (root && p.startsWith(`${root}/`) && (!best || root.length > best.path.length)) best = { id: project.id, path: root }
  }
  return best?.id ?? null
}

/**
 * The place a URL query asks for. An old link (no `engine`) takes the engine,
 * and when it names no scope the project, from its item path; a link with
 * only a scope opens Claude's library. An item path that belongs to another
 * engine or project than the link selects is dropped.
 */
export function libraryPlace(query: Record<string, unknown>, projects: readonly PlaceProject[] = []): LibraryPlace {
  const str = (v: unknown) => (typeof v === 'string' && v !== '' ? v : null)
  let path = str(query.path)
  let projectId = str(query.project)
  const explicitEngine = query.engine === 'claude' || query.engine === 'codex' ? query.engine : null
  const ownerEngine = path ? pathEngine(path, explicitEngine !== 'claude') : null
  const ownerProject = path && isAbsolute(path.replace(/\\/g, '/')) ? pathProject(path, projects) : null
  if (!projectId && query.scope !== 'global' && !explicitEngine && ownerProject) projectId = ownerProject
  // A project in the link means its tab, even without `scope`.
  const scope: LibraryScope = query.scope === 'project' || (query.scope !== 'global' && projectId) ? 'project' : 'global'
  const engine = explicitEngine ?? ownerEngine ?? 'claude'
  const elsewhere =
    (ownerEngine !== null && ownerEngine !== engine) ||
    (ownerProject !== null && (scope === 'global' || (projectId !== null && ownerProject !== projectId)))
  if (elsewhere) path = null
  const account = scope === 'global' && engine === 'codex' ? str(query.account) : null
  return { ...(account ? { codexAccountId: account } : {}), scope, projectId: scope === 'project' ? projectId : null, engine, path }
}

export function libraryQuery(place: LibraryPlace): Record<string, string> {
  const q: Record<string, string> = { scope: place.scope }
  if (place.scope === 'project' && place.projectId) q.project = place.projectId
  if (place.scope === 'global' && place.engine === 'codex' && place.codexAccountId) q.account = place.codexAccountId
  q.engine = place.engine
  if (place.path) q.path = place.path
  return q
}

// ── Links into the old library → files (UX-58) ─────────────────────────────

/** A link `library_materialize` turns into a file (or a skill's folder). */
export interface PlannedLink {
  kind: DiskItemKind
  engine: 'claude' | 'codex'
  name: string
  /** The link, as the list shows it: the id the apply takes back. */
  entry: string
  /** What it points at in the old library: copied in its place. */
  target: string
  git_tracked: boolean
  /** Why it can't be changed (its target is gone, …): left as is. */
  error: string | null
}

/** A project's AGENTS.md whose Puppeteer blocks lose their markers (the text stays). */
export interface PlannedBlocks {
  path: string
  /** `kind:name` of each block. */
  blocks: string[]
  git_tracked: boolean
  error: string | null
}

/** What changes in HOME (`global`) or one project, as `library_materialize_preview` returns it. */
export interface PlannedPlace {
  scope: LibraryScope
  project_id: string | null
  project_name: string | null
  root: string
  links: PlannedLink[]
  agents_md: PlannedBlocks | null
}

export interface MaterializeOutcome {
  done: string[]
  /** Where it stopped; what is in `done` stays done. */
  failed: { path: string; error: string } | null
  /** Confirmed but nothing to do any more. */
  skipped: string[]
}

/** The paths the apply is confirmed for: every link and AGENTS.md the preview can change. */
export function materializePaths(plan: readonly PlannedPlace[]): string[] {
  return plan.flatMap((p) => [
    ...p.links.filter((l) => !l.error).map((l) => l.entry),
    ...(p.agents_md && !p.agents_md.error ? [p.agents_md.path] : []),
  ])
}

/** Counts for the preview: what changes, and how much of it git tracks. */
export function materializeCounts(plan: readonly PlannedPlace[]): { changes: number; inGit: number } {
  const all = plan.flatMap((p) => [...p.links, ...(p.agents_md ? [p.agents_md] : [])])
  return {
    changes: all.filter((x) => !x.error).length,
    inGit: all.filter((x) => !x.error && x.git_tracked).length,
  }
}

// Mirrors FOLDERS in commands/library_disk.rs: Codex has no rule files (its
// instructions are AGENTS.md, under Memory).
const ENGINE_KINDS: Record<LibraryEngine, readonly DiskItemKind[]> = {
  claude: DISK_ITEM_KINDS,
  codex: ['skill', 'command', 'agent'],
}

/** The file kinds an engine's library lists and creates, in both scopes. */
export function engineKinds(engine: LibraryEngine): readonly DiskItemKind[] {
  return ENGINE_KINDS[engine]
}

/** The kinds the New menu offers in an engine's library (the same in both scopes). */
export function createTargets(engine: LibraryEngine): DiskItemKind[] {
  return [...engineKinds(engine)]
}

/**
 * A TOML file as a markdown code block shown byte for byte: the fence is
 * longer than any run of backticks in the file, so none of its lines closes it.
 */
export function tomlFence(content: string): string {
  const longest = Math.max(0, ...[...content.matchAll(/`+/g)].map((m) => m[0].length))
  const fence = '`'.repeat(Math.max(3, longest + 1))
  return `${fence}toml\n${content}\n${fence}`
}

/** A Codex prompt is called as `/name`: Puppeteer's Codex sidecar skips any other name. */
const CODEX_PROMPT_NAME = /^[A-Za-z0-9][\w.:-]*$/

/** Same rule as the backend's create: `validItemName`, and a Codex prompt name that `/` can call. */
export function validNewName(name: string, engine: LibraryEngine, kind: DiskItemKind): boolean {
  if (!validItemName(name)) return false
  return engine !== 'codex' || kind !== 'command' || CODEX_PROMPT_NAME.test(name.trim())
}

/** Same rule as the backend: one path part, not hidden, no `..`. */
export function validItemName(name: string): boolean {
  const n = name.trim()
  return n !== '' && !n.startsWith('.') && !/[/\\]/.test(n) && !n.includes('..')
}
