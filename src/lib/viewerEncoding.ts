// The file viewer's encoding picker: the encodings it offers (WHATWG names,
// the backend's `CHOOSABLE` list in src-tauri/src/commands/files_encoding.rs,
// same order) and the user's choice per file for this session — module memory
// only, never saved. Pure, no '@/' imports.

export const ENCODINGS: readonly string[] = [
  'UTF-8', 'UTF-16LE', 'UTF-16BE', 'Shift_JIS', 'EUC-JP', 'ISO-2022-JP', 'GBK', 'gb18030', 'Big5', 'EUC-KR', 'windows-1252',
]

const MAX_KEYS = 200
// Insertion order = age: a choice is moved to the end, the oldest dropped first.
const chosen = new Map<string, string>()

/** `key`: project + path of the file. `null` goes back to detection. */
export function rememberEncoding(key: string, name: string | null): void {
  chosen.delete(key)
  if (name === null) return
  chosen.set(key, name)
  while (chosen.size > MAX_KEYS) chosen.delete(chosen.keys().next().value as string)
}

export function rememberedEncoding(key: string): string | null {
  return chosen.get(key) ?? null
}
