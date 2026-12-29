// Settings › Routing › the routing table in edit: each engine's Default and
// Minimum as separate model / effort cells, a third "Choose…" state the user
// must resolve before saving, the Minimum values a Default rules out, and the
// Minimum a lower Default clears. Written over a generic ladder so the Codex
// Minimum can reuse every rule. Kept free of Vue / DOM / `@/` imports so it can
// be unit-tested with `node --test`.

import type { RoutingCodexTier, RoutingKindRule, RoutingPolicyVersion, RoutingTableOptions, RoutingTier } from './routing.ts'
import {
  CLAUDE_EFFORTS, CLAUDE_FAMILIES, CODEX_LEVELS, CODEX_SESSION, codexEffortChoices, codexEffortFor, codexSlugChoices, parseTierValue,
  sameTable, tierText,
} from './routing.ts'

/** "Choose…": a cell the user must pick (again); draft-only, never saved. */
export const CHOOSE = null
export type Cell = string | null
/** One side of one engine; null = empty (Agent picks / No minimum / No Codex). */
export type SideDraft = { model: Cell; effort: Cell } | null
/** Row fields the table edits; every rule below walks this list. */
export const EDITED_FIELDS = ['tier', 'floor', 'codex', 'codex_floor'] as const
export type EditedField = (typeof EDITED_FIELDS)[number]
/** `base` = the row as loaded; saving overlays the edited fields on it, so fields the table does not edit survive. */
export type RowDraft = { kind: string; base: RoutingKindRule } & Record<EditedField, SideDraft>
export type Engine = 'claude' | 'codex'
/** Default | Minimum within an engine. */
export type SideName = 'tier' | 'floor'
export type CellName = 'model' | 'effort'
export interface PickAt {
  side: SideName
  cell: CellName
}
export interface SidePair {
  tier: SideDraft
  floor: SideDraft
}
/** What one pick cleared, for its single toast. `before` = `{model} / {effort}` of the cells that had a value. */
export interface Cleared {
  what: 'pair' | 'effort'
  before: string
}
export interface PickResult {
  pair: SidePair
  cleared: Cleared | null
}
export interface RowPickResult {
  row: RowDraft
  cleared: Cleared | null
}
/** A ladder's ranks, higher = stronger; null = not comparable (never disabled or cleared on a guess). */
export interface Ladder {
  modelRank(model: string): number | null
  effortRank(effort: string): number | null
}
/** A "just changed" dot; `before` absent = not known (no "before" line), null = the side was empty. */
export interface CellDot {
  before?: RoutingCodexTier | null
}

/** Select values: NONE = the empty side's option; CHOOSE_VALUE matches no option, so AppSelect shows its placeholder. */
export const NONE = ''
export const CHOOSE_VALUE = '\u0000choose'
/** Engine → its Default / Minimum row fields. */
export const ENGINE_FIELDS: Record<Engine, { tier: EditedField; floor: EditedField }> = {
  claude: { tier: 'tier', floor: 'floor' },
  codex: { tier: 'codex', floor: 'codex_floor' },
}

const rankIn = (list: readonly string[], value: string): number | null => {
  const i = list.indexOf(value)
  return i < 0 ? null : i
}

/** Claude: haiku < sonnet < opus, then low < medium < high (as `tierRank`). */
export const claudeLadder: Ladder = {
  modelRank: (m) => rankIn(CLAUDE_FAMILIES, m),
  effortRank: (e) => rankIn(CLAUDE_EFFORTS, e),
}

/** Codex: a slug earlier in the list of those on is higher; a slug not listed cannot be compared. */
export function codexLadder(o: RoutingTableOptions): Ladder {
  const slugs = codexSlugChoices(o)
  return {
    modelRank: (m) => {
      const i = rankIn(slugs, m)
      return i === null ? null : slugs.length - 1 - i
    },
    effortRank: (e) => rankIn(CODEX_LEVELS, e),
  }
}

export function ladderFor(engine: Engine, o: RoutingTableOptions): Ladder {
  return engine === 'claude' ? claudeLadder : codexLadder(o)
}

/** <0 a lower, 0 same, >0 a higher; null = not comparable. Model first: opus/low > sonnet/high. */
export function compareTiers(l: Ladder, a: RoutingTier, b: RoutingTier): number | null {
  const ma = l.modelRank(a.model)
  const mb = l.modelRank(b.model)
  if (ma === null || mb === null) return null
  if (ma !== mb) return ma - mb
  const ea = l.effortRank(a.effort)
  const eb = l.effortRank(b.effort)
  return ea === null || eb === null ? null : ea - eb
}

/** An effort-only Codex tier's model cell is CODEX_SESSION. */
export function sideFromTier(t: RoutingCodexTier | null | undefined): SideDraft {
  return t ? { model: t.model ?? CODEX_SESSION, effort: t.effort } : null
}

/**
 * A stored model not in `on` (turned off) becomes CHOOSE, effort kept; `on` null = list unknown, kept as stored.
 * Effort only names no model, so nothing of it can be off.
 */
export function sideDraft(t: RoutingCodexTier | null | undefined, on: string[] | null): SideDraft {
  if (!t?.model) return sideFromTier(t)
  return on && !on.includes(t.model) ? { model: CHOOSE, effort: t.effort } : { model: t.model, effort: t.effort }
}

/** Edit start (with `o`: models that are off become CHOOSE) or view (without). */
export function rowDraft(r: RoutingKindRule, o?: RoutingTableOptions): RowDraft {
  const claudeOn = o ? o.claude : null
  // An empty Codex list may only mean "never listed": the cell is kept or cleared, not re-picked.
  const codexOn = o?.codex.length ? codexSlugChoices(o) : null
  return {
    kind: r.kind,
    base: r,
    tier: sideDraft(r.tier, claudeOn),
    floor: sideDraft(r.floor, claudeOn),
    codex: sideDraft(r.codex, codexOn),
    codex_floor: sideDraft(r.codex_floor, codexOn),
  }
}

const complete = (s: SideDraft): s is { model: string; effort: string } => !!s && s.model !== CHOOSE && s.effort !== CHOOSE

export function chooseCells(s: SideDraft): number {
  return s ? Number(s.model === CHOOSE) + Number(s.effort === CHOOSE) : 0
}

/** The row to save, or null while it has a CHOOSE cell. */
export function rowRule(d: RowDraft): RoutingKindRule | null {
  const out: RoutingKindRule = { ...d.base }
  for (const f of EDITED_FIELDS) {
    const s = d[f]
    if (s && !complete(s)) return null
    const tier = s && { model: s.model, effort: s.effort }
    if (f === 'codex' || f === 'codex_floor') out[f] = tier?.model === CODEX_SESSION ? { effort: tier.effort } : tier
    else out[f] = tier
  }
  return out
}

/** The table to save, or null while any row has a CHOOSE cell. */
export function draftTable(rows: RowDraft[]): RoutingKindRule[] | null {
  const out = rows.map(rowRule)
  return out.every((r) => r !== null) ? (out as RoutingKindRule[]) : null
}

/** Cells left to choose on every edited field of every row (both engines): Save waits for 0. */
export function chooseCount(rows: RowDraft[]): number {
  return rows.reduce((n, r) => n + EDITED_FIELDS.reduce((m, f) => m + chooseCells(r[f]), 0), 0)
}

/** The same count split by engine, for the engine tabs: the table only shows one engine's cells. */
export function chooseCountByEngine(rows: RowDraft[]): Record<Engine, number> {
  const count = (e: Engine) => rows.reduce((n, r) => n + chooseCells(r[ENGINE_FIELDS[e].tier]) + chooseCells(r[ENGINE_FIELDS[e].floor]), 0)
  return { claude: count('claude'), codex: count('codex') }
}

/** The edited cells only (`base` left out), to tell an edit that only opened from one that changed something. */
export function draftSnapshot(rows: RowDraft[]): string {
  return JSON.stringify(rows.map((r) => EDITED_FIELDS.map((f) => r[f])))
}

/**
 * Whether leaving the edit throws work away. A complete draft is compared with the stored table; while a cell is
 * to choose there is no table, so it is compared with `start` (its snapshot at edit start): models turned off
 * become CHOOSE when the edit opens, and that alone is not a change.
 */
export function draftChanged(rows: RowDraft[], stored: RoutingKindRule[], start: string): boolean {
  const table = draftTable(rows)
  return table ? !sameTable(table, stored) : draftSnapshot(rows) !== start
}

/** NONE for an empty side, CHOOSE_VALUE for a cell to choose, else the value. */
export function selectValue(s: SideDraft, cell: CellName): string {
  if (!s) return NONE
  const v = s[cell]
  return v === CHOOSE ? CHOOSE_VALUE : v
}

/** `opus / medium`; only the cells that hold a value (`opus`, `high`); '' for an empty side; effort only `{sessionLabel} / low`. */
export function sideText(s: SideDraft | RoutingCodexTier, sessionLabel = ''): string {
  if (!s) return ''
  const model = s.model === undefined || s.model === CODEX_SESSION ? sessionLabel : s.model
  return [model, s.effort].filter((v) => v !== CHOOSE).join(' / ')
}

export function modelChoices(engine: Engine, o: RoutingTableOptions): string[] {
  return engine === 'claude' ? o.claude : codexSlugChoices(o)
}

/** Claude efforts are the same for every family; a Codex slug takes its own (none until one is picked). */
export function effortChoices(engine: Engine, o: RoutingTableOptions, model: Cell): string[] {
  if (engine === 'claude') return o.claude_efforts
  return model === CHOOSE ? [] : codexEffortChoices(o, model)
}

/**
 * Minimum·Model: the models above a complete Default. None while the Default is
 * empty, has a cell to choose or cannot be ranked. The Default's own cells are
 * never limited by the Minimum, so it can be lowered first (the Minimum is then cleared).
 */
export function disabledMinimumModels(l: Ladder, tier: SideDraft, models: string[]): string[] {
  if (!complete(tier)) return []
  const top = l.modelRank(tier.model)
  if (top === null) return []
  return models.filter((m) => {
    const r = l.modelRank(m)
    return r !== null && r > top
  })
}

/** Minimum·Effort: with the Minimum on the Default's model, the efforts above the Default's. */
export function disabledMinimumEfforts(l: Ladder, tier: SideDraft, floor: SideDraft, efforts: string[]): string[] {
  if (!complete(tier) || floor?.model !== tier.model) return []
  return efforts.filter((e) => (compareTiers(l, { model: tier.model, effort: e }, tier) ?? 0) > 0)
}

/** Claude keeps the side's effort after a model pick; on an empty side there is none to keep, so it is to choose. */
export const keepEffort = (_model: string, prev: Cell): Cell => prev

/** Codex re-derives the effort for the slug (the one before if it takes it, else the nearest); none → CHOOSE. */
export function codexEffortAfter(o: RoutingTableOptions): (slug: string, prev: Cell) => Cell {
  return (slug, prev) => codexEffortFor(codexEffortChoices(o, slug), prev)
}

/**
 * The Codex Minimum's effort after a model pick: an empty Minimum put on the
 * Default's slug starts at the Default's effort, so it is not derived above it
 * and cleared at once; otherwise as `codexEffortAfter`.
 */
function codexFloorEffortAfter(o: RoutingTableOptions, tier: SideDraft): (slug: string, prev: Cell) => Cell {
  const derive = codexEffortAfter(o)
  return (slug, prev) => (prev === CHOOSE && complete(tier) && slug === tier.model ? tier.effort : derive(slug, prev))
}

/** Whether the Default sits below the Minimum as far as known: models first, efforts only on the same model. */
function defaultBelow(l: Ladder, tier: SideDraft, floor: SideDraft): boolean {
  if (!tier || !floor || tier.model === CHOOSE || floor.model === CHOOSE) return false
  if (tier.model !== floor.model) {
    const a = l.modelRank(tier.model)
    const b = l.modelRank(floor.model)
    return a !== null && b !== null && a < b
  }
  return complete(tier) && complete(floor) && (compareTiers(l, tier, floor) ?? 0) < 0
}

/**
 * One pick in a Default / Minimum pair, then the conflict rules: a Default now
 * below the Minimum turns the whole Minimum to CHOOSE; a Minimum model equal to
 * the Default's with a higher effort turns only that effort to CHOOSE. A cleared
 * cell is not restored later: the user picks it again, on purpose.
 */
export function pickCell(
  l: Ladder,
  pair: SidePair,
  at: PickAt,
  value: string,
  effortAfter: (model: string, prev: Cell) => Cell,
): PickResult {
  const old = pair[at.side]
  let picked: SideDraft
  if (at.cell === 'model') picked = value === NONE ? null : { model: value, effort: effortAfter(value, old ? old.effort : CHOOSE) }
  else if (old) picked = { ...old, effort: value }
  else return { pair, cleared: null }
  const next: SidePair = { ...pair, [at.side]: picked }

  if (at.side === 'tier' && defaultBelow(l, next.tier, next.floor)) {
    return { pair: { ...next, floor: { model: CHOOSE, effort: CHOOSE } }, cleared: { what: 'pair', before: sideText(next.floor) } }
  }
  const { tier, floor } = next
  if (at.side === 'floor' && at.cell === 'model' && complete(tier) && complete(floor) && floor.model === tier.model) {
    if ((compareTiers(l, floor, tier) ?? 0) > 0) {
      return { pair: { ...next, floor: { ...floor, effort: CHOOSE } }, cleared: { what: 'effort', before: floor.effort } }
    }
  }
  return { pair: next, cleared: null }
}

/**
 * `pickCell` on a row's fields for one engine; returns a new row (the draft's
 * rows are replaced, not mutated). A Codex Minimum lives only with a Codex
 * Default: a first Codex model brings a Minimum equal to it (never below what
 * was picked), "No Codex" drops it. The Claude Minimum stays when the agent picks.
 */
export function pickInRow(row: RowDraft, engine: Engine, at: PickAt, value: string, o: RoutingTableOptions): RowPickResult {
  const f = ENGINE_FIELDS[engine]
  const pair: SidePair = { tier: row[f.tier], floor: row[f.floor] }
  let effortAfter = keepEffort
  if (engine === 'codex') effortAfter = at.side === 'floor' ? codexFloorEffortAfter(o, row.codex) : codexEffortAfter(o)
  const done = pickCell(ladderFor(engine, o), pair, at, value, effortAfter)
  const next: RowDraft = { ...row, [f.tier]: done.pair.tier, [f.floor]: done.pair.floor }
  if (engine === 'codex' && at.side === 'tier' && at.cell === 'model') {
    // Effort only has no slug to be a Minimum: the Minimum goes, and stays empty when a slug is picked again.
    if (!next.codex || next.codex.model === CODEX_SESSION) next.codex_floor = null
    else if (!row.codex) return { row: { ...next, codex_floor: { ...next.codex } }, cleared: null }
  }
  return { row: next, cleared: done.cleared }
}

/** A kept value's label: `slug/effort` as it is, effort only `{sessionLabel} / low`. */
export function keepLabel(value: string, sessionLabel: string): string {
  const kept = parseTierValue(value)
  return kept && !kept.model ? sideText(kept, sessionLabel) : value
}

/** A Codex cell while the Codex list is unknown: kept (`slug/effort`) or cleared (''); a cleared Default drops its Minimum. */
export function keepInRow(row: RowDraft, field: 'codex' | 'codex_floor', value: string): RowDraft {
  const kept = sideFromTier(parseTierValue(value))
  return field === 'codex' && !kept ? { ...row, codex: null, codex_floor: null } : { ...row, [field]: kept }
}

/**
 * The dots of the current version's changes, by kind: a Claude move marks the
 * Default (its old value is known), a new floor marks the Minimum (the old one
 * is not stored), a Codex move marks the Codex Default. `diff` stores a removed
 * floor as no move and no floor, so that shape marks the Minimum too. A Codex
 * floor move marks the Codex Minimum with its old value; it keeps the Codex
 * tier as `from == to` when only the floor moved, which marks no Codex Default.
 */
export function changedCells(v: RoutingPolicyVersion | undefined): Record<string, Partial<Record<EditedField, CellDot>>> {
  const out: Record<string, Partial<Record<EditedField, CellDot>>> = {}
  for (const c of v?.changes ?? []) {
    const cells = (out[c.kind] ??= {})
    const moved = tierText(c.from) !== tierText(c.to)
    if (moved) cells.tier = { before: c.from }
    if (c.floor || (!moved && !c.codex)) cells.floor = {}
    if (c.codex && tierText(c.codex.from) !== tierText(c.codex.to)) cells.codex = { before: c.codex.from }
    if (c.codex?.floor) cells.codex_floor = { before: c.codex.floor.from }
  }
  return out
}
