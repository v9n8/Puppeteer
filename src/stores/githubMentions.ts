import { defineStore } from 'pinia'
import { listen } from '@tauri-apps/api/event'
import { ref } from 'vue'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { composerDefaults } from '@/lib/composerChips'
import {
  MENTIONS_FEATURE,
  MENTIONS_UPDATED_EVENT,
  checkKey,
  isStaleRound,
  type CachedMentions,
  type MentionAccountError,
  type MentionCheck,
  type MentionRow,
  type MuteEntry,
} from '@/lib/githubMentions'
import { useFeaturesStore } from '@/stores/features'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useProjectsStore } from '@/stores/projects'
import { useConductorStore } from '@/stores/conductor'

/** The backend's Mentions list (cache + broadcasts), shared by the screen and the sidebar badge. */
export const useGithubMentionsStore = defineStore('githubMentions', () => {
  const rows = ref<MentionRow[]>([])
  const errors = ref<MentionAccountError[]>([])
  const muted = ref<MuteEntry[]>([])
  // `fetched_at` of the round shown; null before the first (the skeleton shows).
  const fetchedAt = ref<string | null>(null)
  const loading = ref(false)
  // The last round failed as a whole (timeout…): a banner over the kept list.
  const error = ref<string | null>(null)
  // Rows whose Check with AI is starting (button busy).
  const busy = ref<Set<string>>(new Set())

  /** Show a served list; an older round arriving late is ignored. Before the
   * first round the backend only knows the muted list (`fetched_at` empty). */
  function apply(cached: CachedMentions) {
    muted.value = cached.muted
    if (!cached.fetched_at) return
    if (isStaleRound(fetchedAt.value, cached.fetched_at)) return
    rows.value = cached.rows
    errors.value = cached.errors
    fetchedAt.value = cached.fetched_at
  }

  /** Ask the backend for a round (or join the one running). */
  async function refresh() {
    loading.value = true
    error.value = null
    try {
      apply(await invoke<CachedMentions>('refresh_github_mentions'))
    } catch (e) {
      error.value = backendErrorText(e, i18n.global.t)
    } finally {
      loading.value = false
    }
  }

  let syncing: Promise<void> | null = null
  /** Once per window: follow the backend's broadcasts, then show its cache
   * (no GitHub call) — only while the switch is on. */
  function startSync(): Promise<void> {
    syncing ??= (async () => {
      try {
        await listen<CachedMentions>(MENTIONS_UPDATED_EVENT, (ev) => apply(ev.payload))
      } catch {
        /* outside the Tauri shell */
      }
      if (!(await useFeaturesStore().isOnAfterLoad(MENTIONS_FEATURE))) return
      try {
        const cached = await invoke<CachedMentions | null>('get_cached_github_mentions')
        if (cached) apply(cached)
      } catch (err) {
        // The screen's own refresh shows errors; the badge just stays empty.
        console.warn('[githubMentions] cannot read the cached list', err)
      }
    })()
    return syncing
  }

  async function mute(scope: MuteEntry['scope'], key: string, label: string) {
    apply(await invoke<CachedMentions>('mute_github_mention', { scope, key, label }))
  }

  async function unmute(key: string) {
    apply(await invoke<CachedMentions>('unmute_github_mention', { key }))
  }

  async function markOpened(key: string) {
    apply(await invoke<CachedMentions>('mark_github_mention_opened', { key }))
  }

  function setBusy(key: string, on: boolean) {
    const next = new Set(busy.value)
    if (on) next.add(key)
    else next.delete(key)
    busy.value = next
  }

  /** Check with AI: the backend creates and links the run (or gives the linked
   * one), then a new run starts like a PR Inbox review — the project's (else the
   * global) permission mode and engine, the fixed prompt as its first message. */
  async function check(row: MentionRow): Promise<MentionCheck | null> {
    const key = checkKey(row)
    if (busy.value.has(key)) return null
    setBusy(key, true)
    try {
      const answer = await invoke<MentionCheck>('start_github_mention_check', { key: row.key })
      if (answer.goal) {
        const projects = useProjectsStore()
        if (!projects.projects.some((p) => p.id === answer.project_id)) await projects.fetchProjects().catch(() => {})
        const project = projects.projects.find((p) => p.id === answer.project_id)
        await useConductorStore().start(answer.run_id, answer.goal, {
          permissionModeOverride: composerDefaults({
            settings: useAppSettingsStore().settings,
            project: project?.session_defaults,
          }).permissionMode,
        })
      }
      return answer
    } finally {
      setBusy(key, false)
    }
  }

  return { rows, errors, muted, fetchedAt, loading, error, busy, refresh, startSync, mute, unmute, markOpened, check }
})
