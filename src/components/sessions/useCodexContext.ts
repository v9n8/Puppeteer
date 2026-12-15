import { computed, watch } from 'vue'
import { mergeContextModel, meterReading } from '@/lib/contextLimits'
import { pickCacheTtl } from '@/lib/cacheExpiry'
import { codexCatalogWindow } from '@/lib/codexCatalogWindow'
import { EMPTY_CLAUDE_WINDOW, measuredAfterCompact, resolveClaudeLimit } from '@/lib/claudeContext'
import {
  createCodexContext, isCodexContext, mergeCodexHistory, reconcileCodexContext, resolveCodexReading,
} from '@/lib/codexContext'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'

type ContextCore = Pick<RunSessionCore, 'currentRun' | 'currentRunId' | 'session' | 'selection'
  | 'modelOverride' | 'accountDefaults' | 'appSettings' | 'modelCatalog' | 'codexHistory'>
type ContextLog = Pick<RunLog, 'historyContextTokens' | 'historyContextStale' | 'historyModel'
  | 'historyCacheTtlMs' | 'viewingLogRunId'>

export function useCodexContext(core: ContextCore, log: ContextLog) {
  const { currentRun, currentRunId, session, selection, modelOverride, accountDefaults, appSettings, modelCatalog, codexHistory } = core
  const historyForRun = computed(() => !!currentRunId.value && log.viewingLogRunId.value === currentRunId.value)
  const metadata = computed(() => ({
    engine: selection.value?.engine || currentRun.value?.engine,
    accountId: currentRun.value?.codex_account_id || undefined,
    accountChoice: selection.value?.accountId,
    threadId: currentRun.value?.session_id || undefined,
    model: selection.value?.model || currentRun.value?.model || undefined,
  }))
  // A newly loaded tail is reconciled too, so a later pick compares with what was shown.
  watch([metadata, session, historyForRun, codexHistory.state], ([choice, live, hasHistory]) => {
    if (live) live.codexContext = reconcileCodexContext(live.codexContext, choice)
    if (hasHistory) codexHistory.state.value = reconcileCodexContext(codexHistory.state.value, choice)
  }, { immediate: true, flush: 'sync' })

  // One merged state for both engines: Codex reads its reading, Claude its reported window.
  const contextState = computed(() => {
    if (!currentRunId.value) return null
    const history = historyForRun.value ? codexHistory.state.value : createCodexContext()
    const live = session.value?.codexContext
    const folded = live ? mergeCodexHistory(history, live) : history
    return reconcileCodexContext(folded, metadata.value)
  })
  const codexReading = computed(() => {
    const state = contextState.value
    if (!state || !isCodexContext(state)) return null
    const account = state.accountId !== undefined ? state.accountId : selection.value?.accountId
      ?? (currentRun.value?.codex_account_id || accountDefaults.value.codex)
    const model = state.model ?? metadata.value.model
    return resolveCodexReading(state, {
      catalog: codexCatalogWindow(modelCatalog.state, account, model),
      override: appSettings.settings?.context_limit_override,
      warnPercent: Number(appSettings.settings?.context_warn_percent),
    })
  })

  const measured = computed(() => contextState.value && measuredAfterCompact(contextState.value.claude, session.value?.model ?? null))
  const claudeReading = computed(() => codexReading.value ? { tokens: 0, stale: false }
    : measured.value ? { tokens: measured.value, stale: false }
    : meterReading(session.value, { tokens: log.historyContextTokens.value, stale: log.historyContextStale.value }))
  const contextModel = computed(() => mergeContextModel(
    session.value?.model ?? log.historyModel.value ?? currentRun.value?.engine ?? null,
    modelOverride.value,
  ))
  const claudeLimit = computed(() => codexReading.value ? null : resolveClaudeLimit(
    contextState.value?.claude ?? EMPTY_CLAUDE_WINDOW,
    // Not the log preamble's model: that is the run's first model, not its latest.
    { model: contextModel.value, reported: session.value?.model ?? null, override: appSettings.settings?.context_limit_override },
  ))
  return {
    codexReading,
    claudeLimit,
    contextTokens: computed(() => claudeReading.value.tokens),
    contextStale: computed(() => claudeReading.value.stale),
    contextModel,
    composerModelLabel: modelOverride,
    contextRateLimit: computed(() => session.value?.rateLimit ?? null),
    cacheTtlMs: computed(() => codexReading.value ? null : pickCacheTtl(session.value, log.historyCacheTtlMs.value)),
  }
}
