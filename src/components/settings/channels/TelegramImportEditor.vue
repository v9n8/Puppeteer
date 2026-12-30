<script setup lang="ts">
// Settings › Channels, one imported Telegram chat: its threads, and "Import the
// file again to update" (a newer export of the same chat; the import dialog
// pre-selects this chat when the file has it). Chat and thread names come from
// the export: shown with {{ }} only.
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { RotateCw } from 'lucide-vue-next'
import { Banner, Button, Spinner } from '@/components/ui'
import TelegramImportPanel from '@/components/slack/TelegramImportPanel.vue'
import { invoke } from '@/lib/tauri'
import { peerOfChannelId } from '@/lib/telegramImport'
import type { ImportChatLike } from '@/lib/channelTypes'
import { errorCode, type AddSlackThreadResult, type SlackThreadSummary } from '@/stores/slackThreads'
import { useSlackText } from '@/components/slack/useSlackText'

const props = defineProps<{ source: ImportChatLike }>()
const emit = defineEmits<{ done: [results: AddSlackThreadResult[]] }>()

const { t } = useI18n()
const { errorText } = useSlackText()

const threads = ref<SlackThreadSummary[]>([])
const loading = ref(true)
const loadError = ref<string | null>(null)
const reimporting = ref(false)

const chatThreads = computed(() => threads.value.filter((th) => peerOfChannelId(th.channelId) === props.source.key))

onMounted(async () => {
  try {
    threads.value = await invoke<SlackThreadSummary[]>('list_slack_threads', {})
  } catch (e) {
    const { code, detail } = errorCode(e)
    loadError.value = errorText(code, detail)
  } finally {
    loading.value = false
  }
})
</script>

<template>
  <div class="space-y-3 text-xs">
    <p class="text-muted-foreground">{{ t('channels.telegram.importHelp') }}</p>
    <p v-if="loading" class="flex items-center gap-1.5 text-muted-foreground">
      <Spinner size="xs" />
      {{ t('channels.loading') }}
    </p>
    <Banner v-else-if="loadError" tone="destructive" live>{{ loadError }}</Banner>
    <p v-else-if="!chatThreads.length" class="text-muted-foreground">{{ t('channels.telegram.noThreads') }}</p>
    <ul v-else class="max-h-60 space-y-1 overflow-y-auto">
      <li v-for="th in chatThreads" :key="th.id" class="flex items-center gap-2 rounded-md border border-border px-2 py-1.5">
        <span class="min-w-0 flex-1 truncate">{{ th.title }}</span>
        <span v-if="th.channel" class="shrink-0 truncate text-2xs text-muted-foreground">#{{ th.channel }}</span>
        <span class="shrink-0 text-2xs text-muted-foreground">{{ t('slackThread.telegram.replies', th.replyCount) }}</span>
      </li>
    </ul>
    <TelegramImportPanel v-if="reimporting" :preselect="source.key" @done="emit('done', $event)" />
    <div v-else class="flex justify-end">
      <Button size="xs" variant="outline" @click="reimporting = true">
        <RotateCw class="h-3 w-3" />
        {{ t('slackThread.telegram.reimport') }}
      </Button>
    </div>
  </div>
</template>
