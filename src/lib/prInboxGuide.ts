// PR Inbox "Reading guide": a new `review_pr` run marked `guide` that tells the
// user where to start reading a PR, why, and how risky each part is. Pure
// orchestration (deps injected), unit-tested with
// `node --test src/lib/__tests__/prInboxGuide.test.mjs`.
//
// The run is created by `fetch_pr` (project default engine, the reviewer
// account pinned — the same choice as a first review, Claude or Codex) and
// started in plan mode, so the agent reads but cannot edit. The backend keeps
// it apart from the PR's review (src-tauri/src/pr_inbox/guide.rs).

/** Setting key (src-tauri/src/pr_inbox/guide.rs `GUIDE_PROMPT_KEY`); blank = the default prompt. */
export const GUIDE_PROMPT_SETTING = 'pr_inbox.guide_prompt'
/** `fetch_pr`'s `purpose` for a guide (`GUIDE_PURPOSE`). */
export const GUIDE_PURPOSE = 'guide'
/** A guide only reads the code. */
export const GUIDE_PERMISSION_MODE = 'plan'

export interface GuideItem {
  mapped: boolean
  project_id: string | null
  repo_id: string | null
  number: number
  author_login: string
  title: string
  account_id: string
}

export interface GuideFetch {
  projectId: string
  repoId: string
  number: number
  title: string
  accountId: string
  purpose: typeof GUIDE_PURPOSE
}

export interface GuideDeps {
  /** The prompt to start with (`get_pr_inbox_guide_prompt`: the user's or the default). */
  loadPrompt: () => Promise<string>
  /** Create the guide run (`fetch_pr` with `purpose: 'guide'`). */
  fetchGuide: (req: GuideFetch) => Promise<{ id: string }>
  /** The run exists: show "Open guide" even if the start fails. */
  onLinked: (runId: string) => void
  start: (runId: string, prompt: string, permissionMode: string) => Promise<unknown>
}

/** `Guide · PR #N · @author · title`, like the review's title with a prefix. */
export function guideTitle(item: Pick<GuideItem, 'number' | 'author_login' | 'title'>): string {
  return ['Guide', `PR #${item.number}`, item.author_login && `@${item.author_login}`, item.title?.trim()]
    .filter(Boolean)
    .join(' · ')
}

/** A mapped PR that is not already starting a guide (an earlier guide or review is no bar). */
export function canStartGuide(item: Pick<GuideItem, 'mapped' | 'project_id' | 'repo_id'>, busy: boolean): boolean {
  return item.mapped && !!item.project_id && !!item.repo_id && !busy
}

/**
 * Prompt first (a settings error costs nothing), then create the run, link it
 * to its PR, and start it in plan mode. Rejects at the first failing step;
 * returns the new run's id.
 */
export async function startGuideRun(item: GuideItem, deps: GuideDeps): Promise<string> {
  const prompt = await deps.loadPrompt()
  const run = await deps.fetchGuide({
    projectId: item.project_id!,
    repoId: item.repo_id!,
    number: item.number,
    title: guideTitle(item),
    accountId: item.account_id,
    purpose: GUIDE_PURPOSE,
  })
  deps.onLinked(run.id)
  await deps.start(run.id, prompt, GUIDE_PERMISSION_MODE)
  return run.id
}
