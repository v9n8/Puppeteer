// `#` PR mentions in the composer: when `#` opens the PR popup, which cached PRs
// it offers, the `owner/repo#N` token a pick inserts, and the block the sent
// prompt gets for each referenced PR. The PRs come from the in-memory PR Inbox
// and My PRs lists only: typing never asks GitHub. Relative imports only:
// node --test loads this file as is.
import { TRAILING_PUNCT } from './fileLinks.ts'

/** The fields both PR lists (PR Inbox review items, My PRs) share. */
export interface CachedPr {
  account_id: string
  account_label: string
  owner: string
  repo: string
  number: number
  title: string
  html_url: string
  updated_at: string
}

/** The project's GitHub accounts (`Project` in stores/projects). */
export interface PrProjectAccounts {
  github_account_id: string | null
  github_account_ids: readonly string[]
}

export const PR_MENTION_LIMIT = 20

/** What the mention popup shows: rows, an empty-state message, or nothing. */
export type MentionPopupView = 'rows' | 'off' | 'empty' | null

const isBlank = (ch: string) => ch === ' ' || ch === '\t' || ch === '\n'

/**
 * The `#` token right before the caret when it opens the PR popup, else null.
 * The `#` must follow a space or tab with other text before it on its line, so
 * a markdown heading (`# h`, indented too), `abc#`, `owner/repo#12` and `##`
 * stay plain text.
 */
export function prMentionAt(text: string, caret: number): { start: number; query: string } | null {
  let start = caret
  while (start > 0 && !isBlank(text[start - 1])) start--
  if (text[start] !== '#' || start === 0) return null
  const prev = text[start - 1]
  if (prev !== ' ' && prev !== '\t') return null
  const lineStart = text.lastIndexOf('\n', start - 1) + 1
  if (!text.slice(lineStart, start).trim()) return null
  const query = text.slice(start + 1, caret)
  if (query.startsWith('#')) return null
  return { start, query }
}

/** `owner/repo#N`, the text a pick inserts. */
export function prToken(pr: Pick<CachedPr, 'owner' | 'repo' | 'number'>): string {
  return `${pr.owner}/${pr.repo}#${pr.number}`
}

const prKey = (pr: Pick<CachedPr, 'owner' | 'repo' | 'number'>) => prToken(pr).toLowerCase()

const updatedMs = (pr: CachedPr) => {
  const ms = Date.parse(pr.updated_at)
  return Number.isNaN(ms) ? 0 : ms
}

/** Both lists as one: a PR in both keeps its review-list item; newest first. */
export function mergeCachedPrs(inbox: readonly CachedPr[], mine: readonly CachedPr[]): CachedPr[] {
  const byKey = new Map<string, CachedPr>()
  for (const pr of [...inbox, ...mine]) {
    const key = prKey(pr)
    if (!byKey.has(key)) byKey.set(key, pr)
  }
  return [...byKey.values()].sort((a, b) => updatedMs(b) - updatedMs(a))
}

/**
 * The PRs `#` mentions may use: none while PR Reviews is off, even when its
 * lists loaded before it was turned off. The composer and the queued send both
 * read it at use time, so neither adds a chip or a block the other would not.
 */
export function usableCachedPrs(featureOn: boolean, inbox: readonly CachedPr[], mine: readonly CachedPr[]): CachedPr[] {
  return featureOn ? mergeCachedPrs(inbox, mine) : []
}

/**
 * The popup's rows for the text after `#`: digits match the PR number's start
 * (the exact number first), `repo#12` matches the repo and the number's start,
 * anything else `owner/repo` or the title (case-insensitive).
 */
export function matchPrMentions(prs: readonly CachedPr[], query: string, limit = PR_MENTION_LIMIT): CachedPr[] {
  const q = query.trim().toLowerCase()
  if (!q) return prs.slice(0, limit)
  if (/^\d+$/.test(q)) {
    const hits = prs.filter((pr) => String(pr.number).startsWith(q))
    const exact = hits.filter((pr) => String(pr.number) === q)
    return [...exact, ...hits.filter((pr) => String(pr.number) !== q)].slice(0, limit)
  }
  const split = /^(.*)#(\d*)$/.exec(q)
  if (split) {
    const [, repo, num] = split
    return prs
      .filter((pr) => `${pr.owner}/${pr.repo}`.toLowerCase().includes(repo) && String(pr.number).startsWith(num))
      .slice(0, limit)
  }
  return prs
    .filter((pr) => `${pr.owner}/${pr.repo}`.toLowerCase().includes(q) || pr.title.toLowerCase().includes(q))
    .slice(0, limit)
}

const PR_TOKEN_RE = /^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+#\d+$/
const TOKEN_RE = /(?<=^|\s)\S+/g

/** The cached PR a token (`owner/repo#N`, sentence punctuation already cut) names, or null. */
export function cachedPrOf(token: string, prs: readonly CachedPr[]): CachedPr | null {
  if (!PR_TOKEN_RE.test(token)) return null
  const key = token.toLowerCase()
  return prs.find((pr) => prKey(pr) === key) ?? null
}

/** The cached PRs the text names, each once, in first-seen order. */
export function findPrRefs(text: string, prs: readonly CachedPr[]): CachedPr[] {
  if (!prs.length || !text.includes('#')) return []
  const out: CachedPr[] = []
  for (const m of text.matchAll(TOKEN_RE)) {
    const pr = cachedPrOf(m[0].replace(TRAILING_PUNCT, ''), prs)
    if (pr && !out.includes(pr)) out.push(pr)
  }
  return out
}

/** The PR's account is not one of the project's GitHub accounts (none set counts). */
export function isForeignAccount(accountId: string, project: PrProjectAccounts | null | undefined): boolean {
  if (!project) return true
  return project.github_account_id !== accountId && !project.github_account_ids.includes(accountId)
}

// The agent reads the PR itself; the broker hands `gh` the project's GitHub
// credentials, so a PR seen through another account may be out of its reach.
function prLine(pr: CachedPr, project: PrProjectAccounts | null | undefined): string {
  const repo = `${pr.owner}/${pr.repo}`
  const line = `- PR ${prToken(pr)} ${JSON.stringify(pr.title)} <${pr.html_url}> — read it with `
    + `\`gh pr view ${pr.number} -R ${repo}\` / \`gh pr diff ${pr.number} -R ${repo}\``
  if (!isForeignAccount(pr.account_id, project)) return line
  return `${line} (GitHub account ${JSON.stringify(pr.account_label)} is not one of this project's accounts: `
    + 'gh here may not be able to read it)'
}

// The block's head, shared with lib/sideChatPromptTitle, which leaves the block out of a side chat's title.
export const PR_REF_HEAD = 'Referenced pull requests:'

/** The prompt's block for the PRs the text names, or null when it names none. */
export function prReferenceBlock(refs: readonly CachedPr[], project: PrProjectAccounts | null | undefined): string | null {
  if (!refs.length) return null
  return `${PR_REF_HEAD}\n${refs.map((pr) => prLine(pr, project)).join('\n')}`
}

/** `outgoingPrompt`'s reference blocks for a message: [] when it names no cached PR. */
export function prReferenceBlocks(
  text: string,
  prs: readonly CachedPr[],
  project: PrProjectAccounts | null | undefined,
): string[] {
  const block = prReferenceBlock(findPrRefs(text, prs), project)
  return block ? [block] : []
}

/**
 * What the popup shows. The `@` popup only ever shows rows; the PR popup also
 * says when the PR Inbox is off or its lists are empty. A PR query that matches
 * nothing in a filled cache hides it, as `@` does.
 */
export function mentionPopupView(
  open: boolean,
  mode: 'at' | 'pr',
  rowCount: number,
  featureOn: boolean,
  cacheSize: number,
): MentionPopupView {
  if (!open) return null
  if (rowCount) return 'rows'
  if (mode !== 'pr') return null
  if (!featureOn) return 'off'
  return cacheSize ? null : 'empty'
}
