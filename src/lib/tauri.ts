// Import Tauri's core API (`invoke`, `convertFileSrc`) from here, not from
// '@tauri-apps/api/core': the `.mjs` tests replace '@/lib/tauri' with a stub to fake
// backend calls. eslint enforces it (no-restricted-imports in eslint.config.mjs).
// Layering rule: put a new `invoke` call in a store, composable or src/lib module, never
// in a `.vue` file, and import it from '@/lib/tauri'. eslint enforces it too
// (no-restricted-syntax); the old `.vue` call sites sit in VUE_INVOKE_BASELINE in
// eslint.config.mjs and move when touched.
import { convertFileSrc, invoke } from '@tauri-apps/api/core'

export { convertFileSrc, invoke }
