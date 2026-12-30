<script setup lang="ts">
// Import from Telegram: choose a Telegram Desktop JSON export (the native dialog
// starts in Downloads, any OS), then a chat, a forum topic, and the reply chains
// to import, or the whole topic as one thread. The backend reads the file each
// time (inspect, then import) and never keeps its path. Everything read from the
// file is someone else's text: shown with {{ }} only.
//
// Hosts: the Threads screen's Add (into its selected project) and Settings ›
// Channels (Add channel, and a chat's "Import the file again", which passes the
// chat to pre-select).
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { open } from '@tauri-apps/plugin-dialog'
import { downloadDir } from '@tauri-apps/api/path'
import { FileJson } from 'lucide-vue-next'
import { AppSelect, Banner, Button, Checkbox, FormField, Spinner } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { formatDateTime } from '@/lib/dateFormat'
import { errorCode, type AddSlackThreadResult } from '@/stores/slackThreads'
import { useSlackText } from './useSlackText'
import {
  chatForPeer, firstLine, importArgs, sortChains, visibleChains,
  type TelegramExportLike,
} from '@/lib/telegramImport'

const props = defineProps<{
  /** Project the threads go to (the Threads screen's selection). */
  projectId?: string | null
  /** `tg:<peer>` of the chat to pre-select when the file has it. */
  preselect?: string | null
}>()
const emit = defineEmits<{ done: [results: AddSlackThreadResult[]] }>()

const { t } = useI18n()
const { errorText } = useSlackText()

const path = ref<string | null>(null)
const file = ref<TelegramExportLike | null>(null)
const chatKey = ref('')
/** '' = outside topics, else a topic id. */
const topicKey = ref('')
const wholeTopic = ref(false)
const picked = ref<Set<number>>(new Set())
const reading = ref(false)
const importing = ref(false)
const error = ref<string | null>(null)

const chat = computed(() => file.value?.chats.find((c) => c.key === chatKey.value) ?? null)
const topicId = computed(() => (topicKey.value ? Number(topicKey.value) : null))
const chains = computed(() => (chat.value ? sortChains(visibleChains(chat.value.chains, topicId.value)) : []))
const chatOptions = computed(() => (file.value?.chats ?? []).map((c) => ({ value: c.key, label: c.name || c.key })))
const topicOptions = computed(() => [
  { value: '', label: t('slackThread.telegram.noTopic') },
  ...(chat.value?.topics ?? []).map((tp) => ({ value: String(tp.id), label: tp.name || String(tp.id) })),
])
const count = computed(() => (wholeTopic.value && topicId.value !== null ? 1 : picked.value.size))

watch([chatKey, topicKey], () => {
  picked.value = new Set()
  if (topicId.value === null) wholeTopic.value = false
})

function showError(e: unknown) {
  const { code, detail } = errorCode(e)
  error.value = errorText(code, detail)
}

async function choose() {
  error.value = null
  const selected = await open({
    multiple: false,
    directory: false,
    // No Downloads folder known: the dialog opens wherever the OS chooses.
    defaultPath: await downloadDir().catch(() => undefined),
    filters: [{ name: 'JSON', extensions: ['json'] }],
  })
  if (!selected || Array.isArray(selected)) return
  reading.value = true
  try {
    const data = await invoke<TelegramExportLike>('telegram_export_inspect', { path: selected })
    path.value = selected
    file.value = data
    topicKey.value = ''
    chatKey.value = (chatForPeer(data.chats, props.preselect) ?? data.chats[0])?.key ?? ''
  } catch (e) {
    file.value = null
    path.value = null
    showError(e)
  } finally {
    reading.value = false
  }
}

function toggle(rootId: number, on: boolean) {
  const next = new Set(picked.value)
  if (on) next.add(rootId)
  else next.delete(rootId)
  picked.value = next
}

async function submit() {
  if (!path.value || !chat.value || count.value === 0 || importing.value) return
  importing.value = true
  error.value = null
  try {
    const args = importArgs({
      path: path.value,
      chat: chat.value,
      topicId: topicId.value,
      roots: picked.value,
      wholeTopic: wholeTopic.value,
      projectId: props.projectId ?? null,
    })
    emit('done', await invoke<AddSlackThreadResult[]>('telegram_export_import', args))
  } catch (e) {
    showError(e)
  } finally {
    importing.value = false
  }
}
</script>

<template>
  <div class="space-y-3 text-xs">
    <p class="text-muted-foreground">{{ t('slackThread.telegram.pickFile') }}</p>
    <Button size="sm" variant="outline" :disabled="reading || importing" @click="choose">
      <FileJson class="h-3.5 w-3.5" />
      {{ t('slackThread.telegram.choose') }}
    </Button>
    <p v-if="reading" class="flex items-center gap-1.5 text-muted-foreground">
      <Spinner size="xs" />
      {{ t('slackThread.telegram.reading') }}
    </p>
    <Banner v-if="error" tone="destructive" live>{{ error }}</Banner>

    <template v-if="file && !reading">
      <p v-if="file.skipped" class="text-warning">{{ t('slackThread.telegram.skipped', file.skipped) }}</p>
      <p v-if="!file.chats.length" class="text-muted-foreground">{{ t('slackThread.telegram.noChats') }}</p>
      <template v-else>
        <FormField :label="t('slackThread.telegram.pickChat')">
          <AppSelect v-model="chatKey" :options="chatOptions" />
        </FormField>
        <div v-if="chat?.topics.length" class="space-y-1.5">
          <FormField :label="t('slackThread.telegram.pickTopic')">
            <AppSelect v-model="topicKey" :options="topicOptions" />
          </FormField>
          <!-- The box carries the name (a <label> alone may not name it in WebKit); the visible
               text is hidden from screen readers so the name is not read twice. -->
          <label v-if="topicId !== null" class="flex items-center gap-2">
            <Checkbox v-model="wholeTopic" :label="t('slackThread.telegram.wholeTopic')" />
            <span aria-hidden="true">{{ t('slackThread.telegram.wholeTopic') }}</span>
          </label>
        </div>
        <template v-if="!wholeTopic">
          <p v-if="!chains.length" class="text-muted-foreground">{{ t('slackThread.telegram.noChains') }}</p>
          <ul v-else class="max-h-72 space-y-1 overflow-y-auto">
            <li v-for="c in chains" :key="c.rootId">
              <label class="flex cursor-pointer items-start gap-2 rounded-md p-1.5 hover:bg-accent/40">
                <Checkbox
                  :model-value="picked.has(c.rootId)"
                  :label="firstLine(c.rootText) || String(c.rootId)"
                  class="mt-0.5"
                  @update:model-value="toggle(c.rootId, $event)"
                />
                <span class="min-w-0 flex-1">
                  <span class="block truncate">{{ firstLine(c.rootText) || '…' }}</span>
                  <span class="text-2xs text-muted-foreground">
                    {{ t('slackThread.telegram.replies', c.replies) }} · {{ formatDateTime(new Date(c.rootDate * 1000)) }}
                  </span>
                </span>
              </label>
            </li>
          </ul>
        </template>
        <div class="flex justify-end">
          <Button size="sm" :disabled="count === 0 || importing" @click="submit">
            {{ t('slackThread.telegram.importN', count) }}
          </Button>
        </div>
      </template>
    </template>
  </div>
</template>
