<script setup lang="ts">
// Settings → Connections → Channels: every source of every enabled channel type
// (lib/channelTypes) in one list, filtered by type. A row's Validate runs the
// type's validate command; clicking the row opens the type's own modal, and
// "Add channel" its add flow. Slack's sources are MCP servers, so both modals
// hand over to Settings › MCP (`open-place`). `filter` is v-model so
// `?type=slack` deep links land on that type. An import type (Telegram export)
// has no Validate: its rows are imported chats, and its modals import a file. A bot
// (Telegram Bot) is a service row: its chats and last message, Validate runs getMe. The
// Discord bot is one too: its servers, and a warning while its Message Content intent is off.
// Under the list, each source's translate default for new threads
// (ChannelTranslateDefault).
import { formatDateTime } from '@/lib/dateFormat'
import { computed, ref, watch, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, CheckCircle2, MessagesSquare, Plus } from 'lucide-vue-next'
import { invoke } from '@/lib/tauri'
import SettingsSectionHead from './SettingsSectionHead.vue'
import OffChoiceHint from './OffChoiceHint.vue'
import { Banner, BetaBadge, Button, Card, DropdownItem, DropdownMenu, Modal, SegmentedControl, Spinner, type SegmentedOption } from '@/components/ui'
import SlackChannelEditor from '@/components/settings/channels/SlackChannelEditor.vue'
import SlackChannelAdd from '@/components/settings/channels/SlackChannelAdd.vue'
import TelegramImportEditor from '@/components/settings/channels/TelegramImportEditor.vue'
import TelegramImportPanel from '@/components/slack/TelegramImportPanel.vue'
import TelegramBotEditor from '@/components/settings/channels/TelegramBotEditor.vue'
import TelegramBotAdd from '@/components/settings/channels/TelegramBotAdd.vue'
import DiscordBotEditor from '@/components/settings/channels/DiscordBotEditor.vue'
import ChannelTranslateDefault from '@/components/settings/channels/ChannelTranslateDefault.vue'
import { useFeaturesStore } from '@/stores/features'
import { errorCode } from '@/stores/slackThreads'
import { useSlackText } from '@/components/slack/useSlackText'
import { botProblem } from '@/lib/telegramBot'
import type { SettingsPlace } from '@/lib/settingsSections'
import {
  CHANNEL_TYPES, buildChannelRows, channelListState, channelType, effectiveChannelFilter, enabledChannelTypes, filterChannelRows, projectsLine, showsTypeFilter,
  sourceKey, type AnySource, type ChannelFilter, type ChannelRow, type ChannelSources, type ChannelTypeId,
} from '@/lib/channelTypes'

const filter = defineModel<ChannelFilter>('filter', { default: 'all' })
const emit = defineEmits<{
  /** "Open MCP server" / "Add MCP server": the Settings place the host opens. */
  'open-place': [place: SettingsPlace]
}>()

const { t } = useI18n()
const { errorText } = useSlackText()
const features = useFeaturesStore()

// Each type's modals: one source (`source`), and the add flow. Both may emit
// `open-place`, or `done` once they imported something.
const EDITORS: Record<ChannelTypeId, { edit: Component; add: Component }> = {
  slack: { edit: SlackChannelEditor, add: SlackChannelAdd },
  discord: { edit: DiscordBotEditor, add: DiscordBotEditor },
  telegramImport: { edit: TelegramImportEditor, add: TelegramImportPanel },
  telegramBot: { edit: TelegramBotEditor, add: TelegramBotAdd },
}

const types = computed(() => enabledChannelTypes(features.tree))
const sources = ref<ChannelSources>({})
// Per type: its list answered at least once / its last list failed (the text shown).
const loaded = ref<Partial<Record<ChannelTypeId, boolean>>>({})
const failed = ref<Partial<Record<ChannelTypeId, string>>>({})

async function fetchType(id: ChannelTypeId) {
  try {
    sources.value = { ...sources.value, [id]: await invoke<AnySource[]>(channelType(id).listCommand) }
    delete failed.value[id]
  } catch (e) {
    const { code, detail } = errorCode(e)
    failed.value[id] = t('channels.loadFailed', { error: errorText(code, detail) })
  } finally {
    loaded.value[id] = true
  }
}

// No enabled type, no call: the commands of a type that is off refuse anyway. Keyed on
// the ids, so an unrelated feature switch does not list again.
watch(() => types.value.map((d) => d.id).join('|'), () => {
  for (const def of types.value) void fetchType(def.id as ChannelTypeId)
}, { immediate: true })

const rows = computed(() => buildChannelRows(types.value, sources.value))
const activeFilter = computed(() => effectiveChannelFilter(filter.value, types.value))
const visibleRows = computed(() => filterChannelRows(rows.value, activeFilter.value))
const listState = computed(() => channelListState(types.value, loaded.value, failed.value, visibleRows.value.length))
const failures = computed(() => types.value.map((d) => failed.value[d.id as ChannelTypeId]).filter((x): x is string => !!x))
const filterOptions = computed<SegmentedOption<ChannelFilter>[]>(() => [
  { value: 'all', label: t('settings.connections.all') },
  ...types.value.map((def) => ({ value: def.id as ChannelTypeId, label: t(def.labelKey), icon: def.icon })),
])

// --- Validate from the row; each row keeps its own result ---
type Check = { outcome: 'ok'; team: string; at: Date } | { outcome: 'error'; text: string }
const rowKey = (r: { type: string; id: string }) => `${r.type}:${r.id}`
const checks = ref<Record<string, Check>>({})
const checking = ref<Record<string, boolean>>({})

async function validate(row: ChannelRow) {
  const key = rowKey(row)
  if (checking.value[key] || row.status !== 'ready') return
  checking.value[key] = true
  delete checks.value[key]
  try {
    const r = await invoke<{ team: string }>(channelType(row.type).validateCommand, { id: row.id })
    checks.value[key] = { outcome: 'ok', team: r.team, at: new Date() }
  } catch (e) {
    const { code, detail } = errorCode(e)
    checks.value[key] = { outcome: 'error', text: code === 'server_off' ? t('channels.slack.off') : errorText(code, detail) }
  } finally {
    checking.value[key] = false
  }
  // The check refreshed the workspace name the list reads.
  await fetchType(row.type)
}

function checkLine(row: ChannelRow): { outcome: Check['outcome']; text: string } | null {
  const c = checks.value[rowKey(row)]
  if (!c) return null
  if (c.outcome === 'error') return { outcome: 'error', text: c.text }
  const at = t('settings.connections.status.validatedAt', { time: formatDateTime(c.at) })
  return { outcome: 'ok', text: c.team ? `${at} · ${c.team}` : at }
}

function statusText(row: ChannelRow): string {
  if (row.status === 'off') return t('channels.slack.off')
  if (row.status === 'noToken') return t('channels.slack.noToken')
  const problem = rowProblem(row)
  if (problem) return errorText(problem.code, problem.detail)
  return t('settings.connections.status.unvalidated')
}

/** A bot row's token or last-check problem (Telegram and Discord rows carry the same fields). */
function rowProblem(row: ChannelRow) {
  const bot = row.bot ?? row.discord
  return bot ? botProblem(bot) : null
}

function serversText(row: ChannelRow): string {
  const d = row.discord
  if (!d || d.guildCount === null) return t('settings.connections.status.unvalidated')
  return d.guildsMore ? t('channels.discord.serversMany') : t('channels.discord.servers', { n: d.guildCount }, d.guildCount)
}

function projectsText(row: ChannelRow): string {
  const line = projectsLine(row)
  return 'list' in line ? t(line.key, { list: line.list }) : t(line.key)
}

// --- Modals: one source, or a type's add flow ---
const editor = ref<{ type: ChannelTypeId; id: string | null } | null>(null)
const editorSource = computed(() =>
  editor.value?.id ? sources.value[editor.value.type]?.find((s) => sourceKey(s) === editor.value!.id) ?? null : null,
)
const editorTitle = computed(() => {
  const e = editor.value
  if (!e) return ''
  const type = t(channelType(e.type).labelKey)
  const row = e.id ? rows.value.find((r) => r.type === e.type && r.id === e.id) : null
  return row ? `${type} · ${row.label}` : `${t('channels.add')} · ${type}`
})

// Close once the source is gone, or its type is switched off meanwhile.
watch([rows, types], () => {
  const e = editor.value
  if (!e) return
  if (!types.value.some((def) => def.id === e.type)) editor.value = null
  else if (e.id && !editorSource.value) editor.value = null
})

function openPlace(place: SettingsPlace) {
  editor.value = null
  emit('open-place', place)
}

// An import from a modal: its chats (and thread counts) changed.
function onImported() {
  const type = editor.value?.type
  editor.value = null
  if (type) void fetchType(type)
}
</script>

<template>
  <div class="space-y-4">
    <SettingsSectionHead :title="t('channels.section')" :intro="t('channels.intro')">
      <BetaBadge />
    </SettingsSectionHead>
    <Card body-class="p-4 space-y-4" data-settings-id="channels-list">
      <template #header>
        <MessagesSquare class="h-3.5 w-3.5 text-muted-foreground" />
        <span class="text-xs font-semibold">{{ t('channels.section') }}</span>
        <DropdownMenu v-if="types.length" align="right" class="ml-auto">
          <template #trigger>
            <Button size="xs">
              <Plus class="h-3 w-3" />
              {{ t('channels.add') }}
            </Button>
          </template>
          <DropdownItem v-for="def in types" :key="def.id" @click="editor = { type: def.id as ChannelTypeId, id: null }">
            <component :is="def.icon" class="h-3.5 w-3.5 text-muted-foreground" />
            {{ t(def.addLabelKey ?? def.labelKey) }}
          </DropdownItem>
          <OffChoiceHint :types="CHANNEL_TYPES" />
        </DropdownMenu>
      </template>

      <p v-if="listState === 'noSource'" class="text-2xs text-muted-foreground">{{ t('channels.noSource') }}</p>
      <template v-else>
        <Banner v-for="msg in failures" :key="msg" tone="destructive" live>{{ msg }}</Banner>
        <SegmentedControl v-if="showsTypeFilter(types)" :model-value="activeFilter" :options="filterOptions" @update:model-value="filter = $event" />

        <div v-if="listState === 'rows'" class="space-y-2">
          <div
            v-for="row in visibleRows"
            :key="rowKey(row)"
            role="button"
            tabindex="0"
            class="border border-border rounded-md p-3 flex items-center gap-3 cursor-pointer hover:bg-accent/40 transition-colors"
            @click="editor = { type: row.type, id: row.id }"
            @keydown.enter.self="editor = { type: row.type, id: row.id }"
          >
            <component :is="channelType(row.type).icon" class="h-4 w-4 shrink-0 text-muted-foreground" />
            <div class="min-w-0 flex-1">
              <div class="text-sm font-medium truncate">{{ row.label }}</div>
              <div v-if="channelType(row.type).kind === 'import'" class="text-2xs text-muted-foreground truncate">
                <span>{{ t('channels.telegram.threads', row.threadCount ?? 0) }}</span>
                <span v-if="row.lastImportAt"> · {{ t('channels.telegram.lastImport', { time: formatDateTime(row.lastImportAt) }) }}</span>
              </div>
              <div v-else-if="row.bot" class="text-2xs text-muted-foreground truncate">
                <span>{{ t('channels.telegramBot.counts', { watched: row.bot.watched, pending: row.bot.pending }) }}</span>
                <span> · {{ row.bot.lastUpdateAt ? t('channels.telegramBot.lastReceived', { time: formatDateTime(row.bot.lastUpdateAt) }) : t('channels.telegramBot.noMessageYet') }}</span>
                <span v-if="row.bot.pendingFull" class="text-warning"> · {{ t('channels.telegramBot.pendingFull') }}</span>
              </div>
              <div v-else-if="row.discord" class="text-2xs text-muted-foreground truncate">{{ serversText(row) }}</div>
              <div v-else class="text-2xs text-muted-foreground truncate">
                <span>{{ row.team ?? t('channels.slack.unknownTeam') }}</span>
                <span> · {{ projectsText(row) }}</span>
              </div>
              <div
                v-if="channelType(row.type).kind !== 'import' && checkLine(row)"
                class="text-2xs truncate flex items-center gap-1"
                :class="checkLine(row)!.outcome === 'ok' ? 'text-success' : 'text-destructive'"
                :title="checkLine(row)!.text"
              >
                <CheckCircle2 v-if="checkLine(row)!.outcome === 'ok'" class="h-3 w-3 shrink-0" />
                <AlertTriangle v-else class="h-3 w-3 shrink-0" />
                <span class="truncate">{{ checkLine(row)!.text }}</span>
              </div>
              <div
                v-else-if="channelType(row.type).kind !== 'import'"
                class="text-2xs truncate"
                :class="row.status === 'ready' && !rowProblem(row) ? 'text-muted-foreground' : 'text-warning'"
              >{{ statusText(row) }}</div>
            </div>
            <Button
              v-if="channelType(row.type).kind !== 'import'"
              variant="outline"
              size="xs"
              class="shrink-0"
              :disabled="row.status !== 'ready' || checking[rowKey(row)]"
              @click.stop="validate(row)"
            >
              <Spinner v-if="checking[rowKey(row)]" size="xs" />
              {{ t('settings.connections.validate') }}
            </Button>
          </div>
        </div>
        <p v-else-if="listState === 'loading'" class="flex items-center gap-1.5 text-2xs text-muted-foreground">
          <Spinner size="xs" />
          {{ t('channels.loading') }}
        </p>
        <p v-else-if="listState === 'empty'" class="text-2xs text-muted-foreground">{{ t('channels.empty') }}</p>
        <ChannelTranslateDefault :types="types" class="border-t border-border pt-3" />
      </template>
    </Card>

    <Modal :open="!!editor" :title="editorTitle" scroll-body @close="editor = null">
      <div v-if="editor" class="p-4 space-y-3">
        <component
          :is="EDITORS[editor.type].edit"
          v-if="editor.id && editorSource"
          :source="editorSource"
          @open-place="openPlace"
          @done="onImported"
        />
        <component :is="EDITORS[editor.type].add" v-else-if="!editor.id" @open-place="openPlace" @done="onImported" />
      </div>
    </Modal>
  </div>
</template>
