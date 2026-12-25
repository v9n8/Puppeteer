<script setup lang="ts">
// Settings › Channels › Discord: add the bot (no `source`) or edit it. One bot per app: a new
// token replaces the old one. The token lives only in this component's ref (a password
// field), goes to `set_discord_bot_token` once and is cleared on success; the backend checks
// it with Discord and keeps it in the OS secret store. Nothing here stores, logs or echoes
// it. Read only: Puppeteer never posts to Discord. Server names come from Discord: {{ }} only.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Trash2 } from 'lucide-vue-next'
import { Button, Input } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { errorCode } from '@/stores/slackThreads'
import { useSlackText } from '@/components/slack/useSlackText'
import { CONTENT_INTENT_OFF, type DiscordBotLike } from '@/lib/channelTypes'
import { botProblem } from '@/lib/telegramBot'

const props = defineProps<{ source?: DiscordBotLike }>()
const emit = defineEmits<{ done: [] }>()

const { t } = useI18n()
const { errorText } = useSlackText()
const { confirm } = useConfirm()
const { toast } = useToast()

const token = ref('')
const busy = ref(false)
const error = ref<string | null>(null)

/** The stored bot's problem: an unreadable store, the intent being off, or the last check's code. */
const problem = computed(() => {
  const s = props.source
  if (!s) return null
  return botProblem({ ...s, lastError: s.lastError ?? (s.intentOn === false ? CONTENT_INTENT_OFF : null) })
})

const serversLine = computed(() => {
  const s = props.source
  if (!s || s.guildCount === null) return null
  return s.guildsMore ? t('channels.discord.serversMany') : t('channels.discord.servers', { n: s.guildCount }, s.guildCount)
})

function showError(e: unknown) {
  const { code, detail } = errorCode(e)
  error.value = errorText(code, detail)
}

async function save() {
  if (!token.value.trim() || busy.value) return
  busy.value = true
  error.value = null
  try {
    await invoke('set_discord_bot_token', { token: token.value })
    token.value = ''
    emit('done')
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
  }
}

async function remove() {
  const s = props.source
  if (!s || busy.value) return
  if (!(await confirm({ title: t('channels.discord.remove'), message: t('channels.discord.removeConfirm', { name: s.name }) }))) return
  busy.value = true
  error.value = null
  try {
    await invoke('delete_discord_bot', { id: s.id })
    toast.success(t('channels.discord.removed', { name: s.name }))
    emit('done')
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <form class="space-y-3 text-xs" @submit.prevent="save">
    <p class="text-muted-foreground">{{ t('channels.discord.setupHint') }}</p>
    <p class="text-muted-foreground">{{ t('channels.discord.readOnly') }}</p>
    <template v-if="source">
      <p class="font-medium">
        {{ source.name }}
        <span v-if="serversLine" class="font-normal text-muted-foreground"> · {{ serversLine }}</span>
      </p>
      <p v-if="!source.hasToken && !source.tokenUnreadable" class="text-warning">{{ t('channels.discord.noToken') }}</p>
      <p v-else-if="problem" class="text-destructive">{{ errorText(problem.code, problem.detail) }}</p>
      <p v-else class="text-success">{{ t('channels.discord.ready') }}</p>
    </template>
    <div class="space-y-1">
      <p class="font-medium">{{ t('channels.discord.tokenLabel') }}</p>
      <Input v-model="token" type="password" autocomplete="off" spellcheck="false" :aria-label="t('channels.discord.tokenLabel')" :disabled="busy" />
    </div>
    <p v-if="error" class="text-destructive">{{ error }}</p>
    <div class="flex items-center gap-2">
      <Button v-if="source" variant="outline" size="sm" type="button" :disabled="busy" @click="remove">
        <Trash2 class="h-3.5 w-3.5" />
        {{ t('channels.discord.remove') }}
      </Button>
      <Button size="sm" type="submit" class="ml-auto" :disabled="!token.trim() || busy">{{ t('channels.discord.save') }}</Button>
    </div>
  </form>
</template>
