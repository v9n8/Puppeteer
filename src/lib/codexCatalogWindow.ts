import { isCatalogWindow, type FetchedModel } from './engineOptions.ts'
import { NATIVE_SOURCE, verifiedRows, type CatalogState } from './modelCatalog.ts'

type CatalogSource = {
  engine: string
  account_id: string | null
  models: readonly FetchedModel[]
}

/** Read the Codex default from an already loaded desktop or Controller catalog. */
export function codexCatalogWindow(
  catalog: CatalogState | readonly CatalogSource[] | null | undefined,
  accountId: string | null | undefined,
  model: string | null | undefined,
): number | null {
  if (!catalog || !accountId?.trim() || accountId === NATIVE_SOURCE || !model?.trim() || model === 'default') return null
  const rows = 'byAccount' in catalog
    ? verifiedRows(catalog, 'codex', accountId)
    : catalog.find((source) => source.engine === 'codex' && source.account_id === accountId)?.models
  const window = rows?.find((row) => row.value === model)?.context_window
  return isCatalogWindow(window) ? window : null
}
