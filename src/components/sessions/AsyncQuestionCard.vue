<script setup lang="ts">
// A Codex async question (`request_user_input_async`, lib/asyncQuestion) as a
// card: one button per option and an "other answer" field. Codex does not wait
// for it, so the answer goes as a user message (steer or follow-up, through
// the session's `answerQuestion`) that quotes the question. Its state comes from
// the log: the first user message after it answers it or expires it. Only the
// run on screen in RunView can answer; anywhere else (the phone controller,
// another run's log) it renders its default slot, the plain text.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { MessageCircleQuestion } from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import { answerMessage, canSubmit, questionCardState } from '@/lib/asyncQuestion'
import { enterUnlessIme } from '@/lib/imeKey'
import { useRunSessionOptional } from './runSessionContext'

const props = defineProps<{
  entries: readonly StreamEntry[]
  /** Index of the text entry carrying the question. */
  at: number
  runId?: string | null
}>()
const { t } = useI18n()
const session = useRunSessionOptional()

const question = computed(() => {
  const e = props.entries[props.at]
  return e?.kind === 'text' ? e.question : undefined
})
const card = computed(() => {
  if (!question.value || !session || !props.runId || session.currentRunId.value !== props.runId) return null
  return questionCardState(props.entries, props.at, session.chatEligible.value)
})
const several = computed(() => (question.value?.questions.length ?? 0) > 1)

// Per question: the option picked (several questions) and the typed answer, which wins.
const picked = ref<string[]>([])
const typed = ref<string[]>([])
const sending = ref(false)
const busy = computed(() => sending.value || !!session?.sendingFollowUp.value)
const answers = computed(() => (question.value?.questions ?? []).map((_, k) => typed.value[k]?.trim() || picked.value[k] || ''))
const sendable = computed(() => !!question.value && !busy.value && canSubmit(question.value, answers.value))

async function send(list: string[]) {
  const q = question.value
  if (!q || !session || !props.runId || busy.value || !canSubmit(q, list)) return
  sending.value = true
  try {
    if (await session.answerQuestion(props.runId, answerMessage(q, list))) typed.value = []
  } finally {
    sending.value = false
  }
}

const submit = () => void send(answers.value)

const isPicked = (k: number, label: string) => picked.value[k] === label && !typed.value[k]?.trim()

function pick(k: number, label: string) {
  if (!several.value) return void send([label])
  picked.value[k] = label
  typed.value[k] = ''
}
</script>

<template>
  <div v-if="card && question" class="rounded-lg border border-border bg-card px-3 py-2.5 space-y-2.5">
    <div class="flex items-center gap-1.5 text-2xs text-muted-foreground">
      <MessageCircleQuestion class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span class="font-semibold uppercase tracking-wider">{{ t('streamLog.asyncQuestion.title') }}</span>
      <span v-if="card.state === 'answered'" class="text-success/80">· {{ t('streamLog.asyncQuestion.answered') }}</span>
      <span v-else-if="card.state === 'expired'">· {{ t('streamLog.asyncQuestion.expired') }}</span>
    </div>
    <div v-for="(q, k) in question.questions" :key="k" class="space-y-1.5">
      <div class="text-sm text-foreground whitespace-pre-wrap [overflow-wrap:anywhere]">{{ q.title }}</div>
      <div v-if="card.state === 'open'" class="flex flex-wrap gap-1.5">
        <button
          v-for="(label, j) in q.options"
          :key="j"
          type="button"
          class="rounded-md border px-2.5 py-1 text-xs transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-default"
          :class="isPicked(k, label) ? 'border-primary bg-primary/15 text-foreground' : 'border-border hover:bg-foreground/[0.07] text-foreground/85'"
          :aria-pressed="several ? isPicked(k, label) : undefined"
          :disabled="busy"
          @click="pick(k, label)"
        >{{ label }}</button>
      </div>
      <ul v-else-if="card.state === 'expired'" class="pl-4 list-disc text-xs text-muted-foreground">
        <li v-for="(label, j) in q.options" :key="j">{{ label }}</li>
      </ul>
      <input
        v-if="card.state === 'open'"
        v-model="typed[k]"
        type="text"
        class="w-full rounded-md border border-border bg-background px-2 py-1 text-xs text-foreground placeholder:text-foreground/40"
        :placeholder="t('streamLog.asyncQuestion.other')"
        :aria-label="t('streamLog.asyncQuestion.other')"
        :disabled="busy"
        @keydown.enter="enterUnlessIme($event, submit)"
      >
    </div>
    <div v-if="card.state === 'open'" class="flex justify-end">
      <button
        type="button"
        class="rounded-md bg-primary px-3 py-1 text-xs text-primary-foreground transition-opacity cursor-pointer disabled:opacity-50 disabled:cursor-default"
        :disabled="!sendable"
        @click="submit"
      >{{ t('streamLog.asyncQuestion.send') }}</button>
    </div>
    <div v-else-if="card.state === 'answered'" class="text-xs text-foreground/85 whitespace-pre-wrap [overflow-wrap:anywhere]">{{ card.answer }}</div>
  </div>
  <div v-else><slot /></div>
</template>
