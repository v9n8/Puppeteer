<script setup lang="ts">
// "+ Add thread": paste a Slack or Discord thread link (+ optional project). The link is
// checked client-side first (spec §4) for an early hint; the backend's error
// code is the authority and shows inline. Without any Slack token the dialog
// warns (and links to the MCP settings) but still lets the thread be added.
// With Discord on, a Discord link goes to `add_discord_thread` (lib/discordLink parses it).
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Server } from 'lucide-vue-next'
import { Banner, Button, InfoTip, Input, Modal } from '@/components/ui'
import ProjectSelect from '@/components/ProjectSelect.vue'
import { checkThreadLink } from '@/lib/slackThreadUtils'
import { isDiscordLink, parseDiscordLink } from '@/lib/discordLink'
import { addLinkTexts, enabledThreadSources } from '@/lib/threadSources'
import { useFeaturesStore } from '@/stores/features'
import { invoke } from '@/lib/tauri'
import {
  errorCode,
  useSlackThreadsStore,
  type AddSlackThreadResult,
} from '@/stores/slackThreads'
import { useSlackText } from './useSlackText'

const props = defineProps<{
  open: boolean
  /** Project preselected when the dialog opens. */
  defaultProjectId: string | null
}>()

const emit = defineEmits<{
  close: []
  added: [result: AddSlackThreadResult, source: 'slack' | 'discord']
  openMcp: []
}>()

const { t } = useI18n()
const store = useSlackThreadsStore()
const { errorText } = useSlackText()
const features = useFeaturesStore()
const sources = computed(() => enabledThreadSources(features.tree))
const discordOn = computed(() => sources.value.includes('discord'))
const slackOn = computed(() => sources.value.includes('slack'))
/** Placeholder and hints for the sources that are on (Slack-only keeps its texts). */
const linkTexts = computed(() => addLinkTexts(sources.value))
/** A Discord link while Discord is on: parsed and added as a Discord thread. */
const isDiscord = computed(() => discordOn.value && isDiscordLink(url.value))

const url = ref('')
const projectId = ref<string | null>(null)
const submitting = ref(false)
const serverError = ref<string | null>(null)
const noToken = ref(false)
/** Reading DM threads is on for every project (RT-27): a DM link is the backend's to judge. */
const dmOn = ref(false)
const formEl = ref<HTMLElement | null>(null)

watch(
  () => props.open,
  async (open) => {
    if (!open) return
    url.value = ''
    projectId.value = props.defaultProjectId
    serverError.value = null
    submitting.value = false
    noToken.value = false
    dmOn.value = false
    // Slack-only commands: not asked while Slack is off (they would only refuse).
    if (slackOn.value) void invoke<boolean>('get_slack_dm_read').then((on) => { dmOn.value = on }, () => {})
    await nextTick()
    formEl.value?.querySelector('input')?.focus()
    if (!slackOn.value) return
    try {
      noToken.value = (await store.tokenStatus()).state === 'none'
    } catch {
      /* command unavailable: no warning */
    }
  },
  { immediate: true },
)

watch(url, () => {
  serverError.value = null
})

/** Early, client-side hint; empty input shows nothing. */
const linkCheck = computed(() => {
  if (!url.value.trim()) return null
  if (isDiscord.value) {
    const parsed = parseDiscordLink(url.value)
    return parsed.ok ? 'ok' : parsed.code
  }
  // Only Discord on: anything else is not a link this dialog can add.
  if (!slackOn.value && discordOn.value) return 'discord_invalid_link'
  const check = checkThreadLink(url.value)
  return check === 'dm_unsupported' && dmOn.value ? 'ok' : check
})
const clientError = computed(() =>
  linkCheck.value && linkCheck.value !== 'ok' ? errorText(linkCheck.value) : null,
)
const canSubmit = computed(() => linkCheck.value === 'ok' && !submitting.value)

async function submit() {
  if (!canSubmit.value) return
  submitting.value = true
  serverError.value = null
  try {
    const link = url.value.trim()
    const source = isDiscord.value ? 'discord' : 'slack'
    const res = source === 'discord' ? await store.addDiscord(link, projectId.value) : await store.add(link, projectId.value)
    emit('added', res, source)
  } catch (e) {
    const { code, detail } = errorCode(e)
    serverError.value = errorText(code, detail)
  } finally {
    submitting.value = false
  }
}

// Enter in the link field submits (the project picker keeps Enter for itself).
function onKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  if (e.key === 'Enter' && (e.target as HTMLElement | null)?.tagName === 'INPUT') {
    e.preventDefault()
    void submit()
  }
}
</script>

<template>
  <Modal :open="open" :title="t(discordOn ? 'slackThread.add.titleLink' : 'slackThread.add.title')" size="md" @close="emit('close')">
    <div ref="formEl" class="space-y-3 px-4 py-4" @keydown="onKeydown">
      <div class="space-y-1">
        <div class="flex items-center gap-1.5">
          <label class="text-xs font-medium text-foreground">{{ t('slackThread.add.urlLabel') }}</label>
          <InfoTip :text="linkTexts.tipKeys.map((k) => t(k)).join('\n')" />
        </div>
        <Input v-model="url" :placeholder="t(linkTexts.placeholderKey)" spellcheck="false" />
        <p v-if="clientError || serverError" class="text-2xs text-destructive">
          {{ serverError ?? clientError }}
        </p>
      </div>

      <div class="space-y-1">
        <label class="text-xs font-medium text-foreground">{{ t('slackThread.add.project') }}</label>
        <ProjectSelect v-model="projectId" variant="default" />
      </div>

      <Banner v-if="noToken && slackOn && !isDiscord" tone="warning" class="text-xs">
        <div class="space-y-1.5">
          <p>{{ t('slackThread.add.noToken') }}</p>
          <Button variant="outline" size="xs" @click="emit('openMcp')">
            <Server class="h-3 w-3" />
            {{ t('slackThread.banner.openMcp') }}
          </Button>
        </div>
      </Banner>
    </div>

    <template #footer>
      <Button variant="ghost" size="sm" @click="emit('close')">{{ t('common.cancel') }}</Button>
      <Button size="sm" :disabled="!canSubmit" @click="submit">{{ t('slackThread.add.submit') }}</Button>
    </template>
  </Modal>
</template>
