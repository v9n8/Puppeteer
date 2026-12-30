<script setup lang="ts">
// Right pane of the MCP servers screen for a row that is not a stored server:
// a built-in native server (injected at run launch; switched on/off here or per
// project, never deleted) or a recommended catalog entry (one click adds it as
// a stub to finish here).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Plus, Settings2 } from 'lucide-vue-next'
import { Badge, Button, InfoTip, ToggleSwitch } from '@/components/ui'
import DetailHeader from '@/components/listDetail/DetailHeader.vue'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { catalogEnvKeys, type CatalogEntry, type McpRow } from '@/lib/mcpRows'

const props = defineProps<{
  row: McpRow
  /** Catalog rows: their entry (secret keys to fill in). */
  entry: CatalogEntry | null
  /** Built-in rows: their status label. */
  statusLabel: string
  /** Built-in rows: switched on app-wide. */
  enabled?: boolean
  /** Built-in rows: the switch is being applied. */
  toggling?: boolean
  /** Built-in rows that need setup elsewhere (accounts): show a Settings button. */
  configurable?: boolean
  /** Built-in rows: tool groups to list. */
  toolGroups?: string[]
  /** Built-in rows: what the AI uses it for. */
  purpose?: string
  adding: boolean
}>()

const emit = defineEmits<{ add: []; settings: []; toggle: [] }>()

const { t } = useI18n()

const isBuiltin = computed(() => props.row.kind === 'builtin')
const meta = computed(() =>
  isBuiltin.value ? props.statusLabel : `${props.row.transport} · ${t('mcp.detail.notAdded')}`,
)
const envKeys = computed(() => (props.entry ? catalogEnvKeys(props.entry) : { secrets: [], presets: [] }))
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col">
    <DetailHeader :title="row.name">
      <template #meta>{{ meta }}</template>
      <template #actions>
        <template v-if="isBuiltin">
          <Button v-if="configurable" variant="outline" size="sm" @click="emit('settings')">
            <Settings2 class="h-3.5 w-3.5" />
            {{ t('mcp.list.builtin.settings') }}
          </Button>
        </template>
        <Button v-else size="sm" :disabled="adding" @click="emit('add')">
          <Plus class="h-3.5 w-3.5" />
          {{ adding ? t('mcp.list.adding') : t('common.add') }}
        </Button>
      </template>
    </DetailHeader>

    <div class="min-h-0 flex-1 overflow-y-auto px-5">
      <div class="max-w-xl">
        <DetailSection v-if="isBuiltin" :title="t('mcp.detail.status')">
          <div class="flex items-center gap-3">
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-1.5">
                <span class="text-xs font-medium">{{ enabled ? t('mcp.editor.enabled') : t('mcp.editor.disabled') }}</span>
                <InfoTip :text="`${t('mcp.detail.enabledHint')}\n${t('mcp.detail.perProjectHint')}`" />
              </div>
            </div>
            <ToggleSwitch
              :checked="!!enabled"
              :loading="toggling"
              :label="enabled ? t('mcp.list.disable') : t('mcp.list.enable')"
              @toggle="emit('toggle')"
            />
          </div>
        </DetailSection>

        <DetailSection :title="t('mcp.detail.about')" :hint="isBuiltin ? t('mcp.detail.builtinHint') : t('mcp.detail.addHint')">
          <!-- Built-ins appear on every machine unasked: say where they come from. -->
          <dl v-if="isBuiltin" class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-xs leading-relaxed">
            <dt class="text-muted-foreground">{{ t('mcp.detail.source') }}</dt>
            <dd>{{ t('mcp.detail.sourceBuiltin') }}</dd>
            <dt class="text-muted-foreground">{{ t('mcp.editor.description') }}</dt>
            <dd>{{ row.description }}</dd>
            <dt class="text-muted-foreground">{{ t('mcp.detail.purpose') }}</dt>
            <dd>{{ purpose }}</dd>
          </dl>
          <p v-else class="text-xs leading-relaxed">{{ row.description }}</p>
        </DetailSection>

        <DetailSection v-if="isBuiltin" :title="t('mcp.detail.tools')">
          <code class="font-mono text-xs">{{ row.line }}</code>
          <ul v-if="toolGroups?.length" class="mt-2 space-y-1 text-2xs text-muted-foreground">
            <li v-for="group in toolGroups" :key="group">{{ group }}</li>
          </ul>
        </DetailSection>

        <template v-else-if="entry">
          <DetailSection :title="entry.transport === 'stdio' ? t('mcp.detail.command') : t('mcp.editor.url')">
            <code class="block break-all rounded-md bg-muted/60 px-2.5 py-1.5 font-mono text-xs">{{ row.line }}</code>
          </DetailSection>
          <DetailSection v-if="entry.transport === 'stdio'" :title="t('mcp.detail.secretsToFill')">
            <div v-if="envKeys.secrets.length" class="flex flex-wrap gap-1">
              <Badge v-for="key in envKeys.secrets" :key="key" tone="neutral" size="sm" mono>{{ key }}</Badge>
            </div>
            <p v-else class="text-2xs text-muted-foreground">{{ t('mcp.detail.noSecrets') }}</p>
          </DetailSection>
          <DetailSection v-if="envKeys.presets.length" :title="t('mcp.detail.presetValues')">
            <div class="flex flex-wrap gap-1">
              <Badge v-for="pair in envKeys.presets" :key="pair" tone="neutral" size="sm" mono>{{ pair }}</Badge>
            </div>
          </DetailSection>
        </template>
      </div>
    </div>
  </section>
</template>
