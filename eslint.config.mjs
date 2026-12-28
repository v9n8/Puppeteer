import pluginVue from 'eslint-plugin-vue'
import {
  defineConfigWithVueTs,
  vueTsConfigs,
} from '@vue/eslint-config-typescript'
import skipFormatting from '@vue/eslint-config-prettier/skip-formatting'
import pluginVueA11y from 'eslint-plugin-vuejs-accessibility'
import localPlugin from './eslint-rules/index.mjs'

export default defineConfigWithVueTs(
  // Never lint build output / generated artifacts (Cargo target, Vite dist),
  // nor local agent scratch (.puppeteer, tasks): it holds clones with their own
  // tsconfig, which turns every file into a tsconfigRootDir parse error.
  { ignores: ['dist/**', 'src-tauri/target/**', '.puppeteer/**', 'tasks/**'] },
  pluginVue.configs['flat/essential'],
  vueTsConfigs.recommended,
  skipFormatting,
  // `const { dropped, ...rest } = obj` omits a field on purpose; the preset's
  // defaults would flag `dropped`. Every other option keeps its default.
  {
    rules: {
      '@typescript-eslint/no-unused-vars': ['error', { ignoreRestSiblings: true }],
    },
  },
  // Tauri's core API goes through src/lib/tauri.ts: the .mjs tests stub '@/lib/tauri'.
  {
    files: ['src/**/*.ts', 'src/**/*.vue'],
    ignores: ['src/lib/tauri.ts'],
    rules: {
      'no-restricted-imports': ['error', {
        paths: [{
          name: '@tauri-apps/api/core',
          message: "Import invoke / convertFileSrc from '@/lib/tauri'.",
        }],
      }],
    },
  },
  // Accessibility. Every plugin rule gets an explicit level instead of the
  // plugin's flat/recommended preset, which would make all of them errors and
  // add browser globals. Levels follow the hit counts measured over src/ when
  // the plugin was enabled.
  {
    files: ['**/*.vue'],
    plugins: { 'vuejs-accessibility': pluginVueA11y },
    rules: {
      // No hits when enabled: keep the codebase clean of them.
      'vuejs-accessibility/alt-text': 'error',
      'vuejs-accessibility/anchor-has-content': 'error',
      'vuejs-accessibility/aria-props': 'error',
      'vuejs-accessibility/aria-role': 'error',
      'vuejs-accessibility/aria-unsupported-elements': 'error',
      'vuejs-accessibility/heading-has-content': 'error',
      'vuejs-accessibility/iframe-has-title': 'error',
      'vuejs-accessibility/no-access-key': 'error',
      'vuejs-accessibility/no-distracting-elements': 'error',
      'vuejs-accessibility/no-redundant-roles': 'error',
      'vuejs-accessibility/no-role-presentation-on-focusable': 'error',
      'vuejs-accessibility/role-has-required-aria-props': 'error',
      'vuejs-accessibility/tabindex-no-positive': 'error',
      // Existing hits across many components: warn until they are fixed file by file.
      // The default demands nesting AND `for`; a label wrapping its field is enough.
      'vuejs-accessibility/label-has-for': ['warn', { required: { some: ['nesting', 'id'] } }],
      'vuejs-accessibility/no-static-element-interactions': 'warn',
      'vuejs-accessibility/form-control-has-label': 'warn',
      'vuejs-accessibility/click-events-have-key-events': 'warn',
      'vuejs-accessibility/mouse-events-have-key-events': 'warn',
      'vuejs-accessibility/interactive-supports-focus': 'warn',
      'vuejs-accessibility/media-has-caption': 'warn',
      'vuejs-accessibility/no-autofocus': 'warn',
      'vuejs-accessibility/no-aria-hidden-on-focusable': 'warn',
      // Deprecated by the plugin: `change` is keyboard-accessible in current browsers.
      'vuejs-accessibility/no-onchange': 'off',
    },
  },
  // A UI primitive is restyled through its own variants, not with classes at the
  // call site. Existing offenders are listed in the rule's baseline JSON.
  {
    files: ['src/**/*.vue'],
    ignores: ['src/components/ui/**'],
    plugins: { puppeteer: localPlugin },
    rules: { 'puppeteer/no-primitive-restyle': 'error' },
  },
  // UI primitives are one-word tags on purpose (`<Button>`, `<Card>`; DESIGN_SYSTEM.md),
  // so adding a variant to one does not trip lint-changed on its name.
  {
    files: ['src/components/ui/**/*.vue'],
    rules: { 'vue/multi-word-component-names': 'off' },
  },
)
