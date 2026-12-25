// Import Tauri `invoke` from here, not from '@tauri-apps/api/core': the `.mjs` tests
// replace '@/lib/tauri' with a stub to fake backend calls.
// Layering rule: put a new `invoke` call in a store, composable or src/lib module, never
// in a `.vue` file, and import it from '@/lib/tauri'. Old call sites move when touched.
import { invoke } from '@tauri-apps/api/core'

export { invoke }
