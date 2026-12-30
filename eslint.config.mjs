import pluginVue from 'eslint-plugin-vue'
import {
  defineConfigWithVueTs,
  vueTsConfigs,
} from '@vue/eslint-config-typescript'
import skipFormatting from '@vue/eslint-config-prettier/skip-formatting'
import pluginVueA11y from 'eslint-plugin-vuejs-accessibility'
import localPlugin from './eslint-rules/index.mjs'

// .vue files that already called `invoke` when the layering rule below was added
// (generated with ESLint itself). The list only shrinks: move a file's calls into a
// store or composable when touching it, then drop it here; a test fails on a stale entry.
export const VUE_INVOKE_BASELINE = [
  'src/App.vue',
  'src/components/CalendarReminder.vue',
  'src/components/FeaturesSettings.vue',
  'src/components/FileTree.vue',
  'src/components/FileTreeNode.vue',
  'src/components/InterruptedRunsBanner.vue',
  'src/components/KeymapSettings.vue',
  'src/components/PermissionNotifier.vue',
  'src/components/SelectionToolbar.vue',
  'src/components/SettingsBackup.vue',
  'src/components/TranslatePopover.vue',
  'src/components/WhatsNewToast.vue',
  'src/components/fileViewer/renderers/LargeTextRenderer.vue',
  'src/components/fileViewer/renderers/QuickLookRenderer.vue',
  'src/components/import/ConfigImportDialog.vue',
  'src/components/library/LibraryEntryDetail.vue',
  'src/components/library/LibraryMaterializeDialog.vue',
  'src/components/library/LibraryNewMenu.vue',
  'src/components/library/SkillProposals.vue',
  'src/components/mcp/McpSlackDm.vue',
  'src/components/notes/NotesOptionsPopover.vue',
  'src/components/prInbox/PrInboxDisplayPopover.vue',
  'src/components/prInbox/PrInboxRereviewPromptModal.vue',
  'src/components/processes/DevServersCard.vue',
  'src/components/processes/WorktreeScriptLogModal.vue',
  'src/components/processes/WorktreeScriptsCard.vue',
  'src/components/projects/ProjectDetailPane.vue',
  'src/components/projects/ProjectLibrary.vue',
  'src/components/projects/ProjectSlackDm.vue',
  'src/components/projects/ProjectWorktreeScripts.vue',
  'src/components/remote/DeviceRelaySettings.vue',
  'src/components/remote/RemotePushSettings.vue',
  'src/components/sessions/LimitResumeChip.vue',
  'src/components/sessions/LinkedSessionsMenu.vue',
  'src/components/sessions/RoutingRating.vue',
  'src/components/settings/AboutSettings.vue',
  'src/components/settings/AutoBackupSettings.vue',
  'src/components/settings/AwsProfileImport.vue',
  'src/components/settings/ChannelsSettings.vue',
  'src/components/settings/ConnectionsSettings.vue',
  'src/components/settings/GeneralSettings.vue',
  'src/components/settings/GoogleAccountsSettings.vue',
  'src/components/settings/McpSettings.vue',
  'src/components/settings/MemorySettings.vue',
  'src/components/settings/ModelSettings.vue',
  'src/components/settings/RoutingPolicyTable.vue',
  'src/components/settings/RoutingPolicyVersions.vue',
  'src/components/settings/RoutingSettings.vue',
  'src/components/settings/channels/DiscordBotEditor.vue',
  'src/components/settings/channels/SlackChannelEditor.vue',
  'src/components/settings/channels/TelegramBotAdd.vue',
  'src/components/settings/channels/TelegramBotEditor.vue',
  'src/components/settings/channels/TelegramImportEditor.vue',
  'src/components/slack/SlackAddDialog.vue',
  'src/components/slack/TelegramBotThreadAdd.vue',
  'src/components/slack/TelegramImportPanel.vue',
  'src/components/trash/TrashItemList.vue',
  'src/components/trash/TrashSessionsTab.vue',
  'src/views/FileViewerWindow.vue',
  'src/views/LibraryView.vue',
  'src/views/SchedulesView.vue',
  'src/views/ServersView.vue',
  'src/views/SessionSearchView.vue',
  'src/views/StatsView.vue',
  'src/views/TrashView.vue',
]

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
  // Layering: a new `invoke` call goes in a store, composable or src/lib module, so
  // the .mjs tests can cover it. Files that called it before the rule are baselined.
  {
    files: ['src/**/*.vue'],
    ignores: VUE_INVOKE_BASELINE,
    rules: {
      'no-restricted-syntax': ['error', {
        selector: "CallExpression[callee.name='invoke']",
        message: 'Call invoke from a store, composable or src/lib module, not from a .vue file (src/lib/tauri.ts).',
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
      // A control inside FormField is labelled by it (lib/formFieldContext). The plugin
      // takes any FormField ancestor as the label, also a `group` field or its #aside
      // slot, which give the control no id: there each control keeps its own
      // aria-label, and this rule no longer checks it.
      'vuejs-accessibility/form-control-has-label': ['warn', { labelComponents: ['FormField'] }],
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
  // Forms keep one look: field labels come from FormField, group headings from
  // SectionLabel, loading from Spinner. Kept offenders are in the rule's baseline
  // JSON. The phone UI (src/controller) has its own touch styles (DESIGN_SYSTEM.md §5).
  {
    files: ['src/**/*.vue'],
    ignores: ['src/components/ui/**', 'src/controller/**'],
    plugins: { puppeteer: localPlugin },
    rules: { 'puppeteer/no-raw-form-chrome': 'error' },
  },
  // UI primitives are one-word tags on purpose (`<Button>`, `<Card>`; DESIGN_SYSTEM.md),
  // so adding a variant to one does not trip lint-changed on its name.
  {
    files: ['src/components/ui/**/*.vue'],
    rules: { 'vue/multi-word-component-names': 'off' },
  },
)
