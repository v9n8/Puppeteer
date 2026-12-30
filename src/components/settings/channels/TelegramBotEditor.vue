<script setup lang="ts">
// Settings › Channels, one Telegram bot: the groups it was added to and what Puppeteer does
// with each (Watch / Stop watching / Ignore; only watched chats keep messages), the privacy
// mode hint, and Remove (stops polling, deletes the token and the buffer; added threads stay).
// Chat titles are someone else's data: shown with {{ }} only.
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, Trash2 } from 'lucide-vue-next'
import { Banner, Button, Spinner } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { formatDateTime } from '@/lib/dateFormat'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { errorCode } from '@/stores/slackThreads'
import { useSlackText } from '@/components/slack/useSlackText'
import type { BotSourceLike } from '@/lib/channelTypes'
import { botLabel, botProblem, chatActions, stateOf, type ChatAction, type TelegramBotChatLike } from '@/lib/telegramBot'

const props = defineProps<{ source: BotSourceLike }>()
const emit = defineEmits<{ done: [] }>()

const { t } = useI18n()
const { errorText } = useSlackText()
const { confirm } = useConfirm()
const { toast } = useToast()

const chats = ref<TelegramBotChatLike[]>([])
const loading = ref(true)
const busy = ref(false)
const error = ref<string | null>(null)

const ACTION_LABELS: Record<ChatAction, string> = {
  watch: 'channels.telegramBot.watch',
  unwatch: 'channels.telegramBot.unwatch',
  ignore: 'channels.telegramBot.ignore',
}

function showError(e: unknown) {
  const { code, detail } = errorCode(e)
  error.value = errorText(code, detail)
}

async function load() {
  try {
    chats.value = await invoke<TelegramBotChatLike[]>('list_telegram_bot_chats', { botId: props.source.id })
  } catch (e) {
    showError(e)
  } finally {
    loading.value = false
  }
}

async function act(chat: TelegramBotChatLike, action: ChatAction) {
  if (busy.value) return
  busy.value = true
  error.value = null
  try {
    await invoke('set_telegram_chat_state', { botId: props.source.id, chatId: chat.chatId, chatState: stateOf(action) })
    await load()
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
  }
}

async function remove() {
  const name = props.source.username
  if (busy.value || !(await confirm({ title: t('channels.telegramBot.remove'), message: t('channels.telegramBot.removeConfirm', { name }) }))) return
  busy.value = true
  error.value = null
  try {
    await invoke('remove_telegram_bot', { id: props.source.id })
    toast.success(t('channels.telegramBot.removed', { name }))
    emit('done')
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
  }
}

onMounted(load)
</script>

<template>
  <div class="space-y-3 text-xs">
    <p class="text-muted-foreground">{{ t('channels.telegramBot.privacyHint') }}</p>
    <p v-if="!source.hasToken && !source.tokenUnreadable" class="text-warning">{{ t('channels.telegramBot.noToken') }}</p>
    <p v-else-if="botProblem(source)" class="text-destructive">{{ errorText(botProblem(source)!.code, botProblem(source)!.detail) }}</p>
    <p v-if="source.pendingFull" class="text-warning">{{ t('channels.telegramBot.pendingFull') }}</p>
    <p class="text-muted-foreground">
      {{ source.lastUpdateAt ? t('channels.telegramBot.lastReceived', { time: formatDateTime(source.lastUpdateAt) }) : t('channels.telegramBot.noMessageYet') }}
    </p>
    <p v-if="loading" class="flex items-center gap-1.5 text-muted-foreground">
      <Spinner size="xs" />
      {{ t('channels.loading') }}
    </p>
    <p v-else-if="!chats.length" class="text-muted-foreground">{{ t('channels.telegramBot.noChats') }}</p>
    <ul v-else class="max-h-72 space-y-1 overflow-y-auto">
      <li v-for="chat in chats" :key="chat.chatId" class="space-y-1 rounded-md border border-border px-2 py-1.5">
        <div class="flex items-center gap-2">
          <span class="min-w-0 flex-1 truncate font-medium">{{ chat.title || chat.peer }}</span>
          <span v-if="chat.state === 'pending'" class="shrink-0 text-2xs text-warning">{{ t('channels.telegramBot.pending') }}</span>
          <Button
            v-for="action in chatActions(chat.state)"
            :key="action"
            size="xs"
            :variant="action === 'watch' ? 'primary' : 'outline'"
            :disabled="busy"
            @click="act(chat, action)"
          >
            {{ t(ACTION_LABELS[action]) }}
          </Button>
        </div>
        <p v-if="chat.left" class="text-2xs text-muted-foreground">{{ t('channels.telegramBot.left') }}</p>
        <p v-if="chat.gapWarning" class="flex items-center gap-1 text-2xs text-warning">
          <AlertTriangle class="h-3 w-3 shrink-0" />
          {{ t('channels.telegramBot.gapWarning') }}
        </p>
      </li>
    </ul>
    <Banner v-if="error" tone="destructive" live>{{ error }}</Banner>
    <div class="flex justify-end">
      <Button size="xs" variant="destructive" :disabled="busy" :aria-label="`${t('channels.telegramBot.remove')} ${botLabel(source)}`" @click="remove">
        <Trash2 class="h-3 w-3" />
        {{ t('channels.telegramBot.remove') }}
      </Button>
    </div>
  </div>
</template>
