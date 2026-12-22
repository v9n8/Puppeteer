import pluginVue from 'eslint-plugin-vue'
import {
  defineConfigWithVueTs,
  vueTsConfigs,
} from '@vue/eslint-config-typescript'
import skipFormatting from '@vue/eslint-config-prettier/skip-formatting'

export default defineConfigWithVueTs(
  // Never lint build output / generated artifacts (Cargo target, Vite dist),
  // nor local agent scratch (.puppeteer, tasks): it holds clones with their own
  // tsconfig, which turns every file into a tsconfigRootDir parse error.
  { ignores: ['dist/**', 'src-tauri/target/**', '.puppeteer/**', 'tasks/**'] },
  pluginVue.configs['flat/essential'],
  vueTsConfigs.recommended,
  skipFormatting,
)
