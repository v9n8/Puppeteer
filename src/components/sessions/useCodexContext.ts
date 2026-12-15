import { computed, watch } from 'vue'
import { mergeContextModel, meterReading } from '@/lib/contextLimits'
import { pickCacheTtl } from '@/lib/cacheExpiry'
import { codexCatalogWindow } from '@/lib/codexCatalogWindow'
import {
  createCodexContext, isCodexContext, mergeCodexHistory, reconcileCodexContext, resolveCodexReading,
} from '@/lib/codexContext'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'

type ContextCore = Pick<RunSessionCore, 'currentRun' | 'currentRunId' | 'session' | 'selection'
  | 'modelOverride' | 'accountDefaults' | 'appSettings' | 'modelCatalog'>
type ContextLog = Pick<RunLog, 'historyContextTokens' | 'historyContextStale' | 'historyModel'
  | 'historyCacheTtlMs' | 'historyCodexContext' | 'viewingLogRunId'>

export function useCodexContext(core: ContextCore, log: ContextLog) {
  const { currentRun, currentRunId, session, selection, modelOverride, accountDefaults, appSettings, modelCatalog } = core
  const historyForRun = computed(() => !!currentRunId.value && log.viewingLogRunId.value === currentRunId.value)
  const metadata = computed(() => ({
    engine: selection.value?.engine || currentRun.value?.engine,
    accountId: currentRun.value?.codex_account_id || undefined,
    accountChoice: selection.value?.accountId,
    threadId: currentRun.value?.session_id || undefined,
    model: selection.value?.model || currentRun.value?.model || undefined,
  }))
  // A newly loaded tail is reconciled too, so a later pick compares with what was shown.
  watch([metadata, session, historyForRun, log.historyCodexContext], ([choice, live, hasHistory]) => {
    if (live) live.codexContext = reconcileCodexContext(live.codexContext, choice)
    if (hasHistory) log.historyCodexContext.value = reconcileCodexContext(log.historyCodexContext.value, choice)
  }, { immediate: true, flush: 'sync' })

  const codexReading = computed(() => {
    if (!currentRunId.value) return null
    const history = historyForRun.value ? log.historyCodexContext.value : createCodexContext()
    const live = session.value?.codexContext
    const folded = live ? mergeCodexHistory(history, live) : history
    const state = reconcileCodexContext(folded, metadata.value)
    if (!isCodexContext(state)) return null
    const account = state.accountId !== undefined ? state.accountId : selection.value?.accountId
      ?? (currentRun.value?.codex_account_id || accountDefaults.value.codex)
    const model = state.model ?? metadata.value.model
    return resolveCodexReading(state, {
      catalog: codexCatalogWindow(modelCatalog.state, account, model),
      override: appSettings.settings?.context_limit_override,
      warnPercent: Number(appSettings.settings?.context_warn_percent),
    })
  })

  const claudeReading = computed(() => codexReading.value ? { tokens: 0, stale: false }
    : meterReading(session.value, { tokens: log.historyContextTokens.value, stale: log.historyContextStale.value }))
  const contextModel = computed(() => mergeContextModel(
    session.value?.model ?? log.historyModel.value ?? currentRun.value?.engine ?? null,
    modelOverride.value,
  ))
  return {
    codexReading,
    contextTokens: computed(() => claudeReading.value.tokens),
    contextStale: computed(() => claudeReading.value.stale),
    contextModel,
    composerModelLabel: modelOverride,
    contextRateLimit: computed(() => session.value?.rateLimit ?? null),
    cacheTtlMs: computed(() => codexReading.value ? null : pickCacheTtl(session.value, log.historyCacheTtlMs.value)),
  }
}
