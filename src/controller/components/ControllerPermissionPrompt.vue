<script setup lang="ts">
/**
 * Controller-side permission prompt. A slim, touch-first
 * counterpart of the app's `PermissionPrompt.vue` (no keyboard hints, no plan
 * review). Decisions carry an explicit scope:
 * `*_once` for this call, `*_always` for the desktop's per-project standing
 * choice, keyed by tool name exactly like the desktop's Always buttons.
 *
 * Two layouts:
 *  - `session` (default): fills the bottom of the session view; Deny / Allow
 *    plus a separate full-width "Always allow … for this project" row.
 *  - `inbox`: a card in the Inbox list: Deny / Allow, a separate "Always allow
 *    … for this project" row with Deny always behind ⋯, and a context line
 *    naming the run.
 *
 * For `AskUserQuestion` there is no "allow/deny" — Claude is asking the user to
 * pick from structured options. We mirror the desktop `PermissionPrompt.vue`
 * (single/multi select + a freeform "Other"), then submit the selections as
 * `answers` alongside an `allow_once` decision (the once-only gate is unchanged).
 *
 * It reuses the shared design tokens, the `Button` primitive and `DiffView` so
 * it stays visually consistent with the main app.
 */
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ShieldAlert, FileEdit, HelpCircle, Check, CheckCheck, Ban, ChevronRight, MoreHorizontal, X } from 'lucide-vue-next'
import { Button, Checkbox, DropdownItem, DropdownMenu } from '@/components/ui'

const { t } = useI18n()
import DiffView from '@/components/DiffView.vue'
import type { PermissionRequest } from '@/lib/permissionRequest'
import type { QuestionAnswers, RemoteDecision } from '../protocol'

const props = withDefaults(
  defineProps<{
    request: PermissionRequest
    variant?: 'session' | 'inbox'
    /** Inbox only: which run is asking (project · run · age). */
    context?: string
    /** The Host accepts Always from a Controller (an older one does not). */
    allowAlways?: boolean
  }>(),
  { variant: 'session', context: '', allowAlways: true },
)
const inbox = computed(() => props.variant === 'inbox')
const emit = defineEmits<{
  decide: [decision: RemoteDecision]
  answer: [answers: QuestionAnswers]
  /** Inbox only: the context line was tapped — open the asking run. */
  open: []
}>()

function asObject(v: unknown): Record<string, unknown> {
  return v && typeof v === 'object' ? (v as Record<string, unknown>) : {}
}
function str(v: unknown): string {
  return typeof v === 'string' ? v : ''
}

const input = computed(() => asObject(props.request.tool_input))

const filePath = computed(() => {
  const p = input.value['file_path'] ?? input.value['path']
  return typeof p === 'string' ? p : ''
})

// --- AskUserQuestion --------------------------------------------------------
const isQuestions = computed(() => props.request.tool_name === 'AskUserQuestion')

interface QuestionOption {
  label: string
  description: string
}
interface Question {
  question: string
  header: string
  multiSelect: boolean
  options: QuestionOption[]
  /** Codex `isSecret`: the answer is a secret, so the field hides what is typed. */
  isSecret: boolean
  /** Codex `isOther`: false drops the free-text field (Claude questions never send it). */
  isOther: boolean
}

const questions = computed<Question[]>(() => {
  if (!isQuestions.value) return []
  const raw = input.value['questions']
  if (!Array.isArray(raw)) return []
  return raw.map((q) => {
    const o = asObject(q)
    const opts = Array.isArray(o['options'])
      ? (o['options'] as unknown[])
          .map((x) => {
            const oo = asObject(x)
            return { label: str(oo['label']), description: str(oo['description']) }
          })
          .filter((x) => x.label)
      : []
    return {
      question: str(o['question']),
      header: str(o['header']),
      multiSelect: o['multiSelect'] === true,
      options: opts,
      isSecret: o['isSecret'] === true,
      isOther: o['isOther'] !== false,
    }
  })
})

// Per-question selected labels + freeform "Other" text, indexed by question.
const selected = ref<string[][]>([])
const other = ref<string[]>([])

watch(
  questions,
  (qs) => {
    selected.value = qs.map(() => [])
    other.value = qs.map(() => '')
  },
  { immediate: true },
)

function isSelected(qi: number, label: string): boolean {
  return (selected.value[qi] ?? []).includes(label)
}

function toggleOption(qi: number, label: string): void {
  const q = questions.value[qi]
  if (!q) return
  const cur = selected.value[qi] ?? []
  if (q.multiSelect) {
    selected.value[qi] = cur.includes(label) ? cur.filter((l) => l !== label) : [...cur, label]
  } else {
    selected.value[qi] = cur.includes(label) ? [] : [label]
  }
}

/** Combined answer for a question: selected labels plus any "Other" text. */
function answerFor(qi: number): string {
  const parts = [...(selected.value[qi] ?? [])]
  const free = (other.value[qi] ?? '').trim()
  if (free) parts.push(free)
  return parts.join(', ')
}

// A question without options keeps the field whatever `isOther` says: there is
// nothing else to answer it with. Then the field is the answer, not an "Other".
function showOther(q: Question): boolean {
  return q.isOther || q.options.length === 0
}
function otherLabel(q: Question): string {
  return t(q.options.length ? 'permission.otherPlaceholder' : 'permission.answerPlaceholder')
}

const canSubmit = computed(
  () => questions.value.length > 0 && questions.value.every((_, i) => answerFor(i).length > 0),
)

function submitAnswers(): void {
  if (!canSubmit.value) return
  const answers: QuestionAnswers = {}
  questions.value.forEach((q, i) => {
    answers[q.question] = answerFor(i)
  })
  emit('answer', answers)
}

// --- Generic tool permission (Edit/Write/Bash/…) ---------------------------
// "Always" needs a stable key, as on the desktop: bare `MCP` (an engine that
// could not name the server/tool) would allow every MCP call, and a plan review
// is not a tool to remember. Those stay once-only.
// A broker prompt (gh / ssh / aws …) is once-only, and an older Host refuses
// Always outright.
const canRemember = computed(
  () =>
    props.allowAlways &&
    !props.request.once_only &&
    !['MCP', 'ExitPlanMode', 'AskUserQuestion'].includes(props.request.tool_name),
)
// Codex keys Google MCP prompts on the whole server (Drive + Gmail + Calendar).
const broadRememberWarning = computed(
  () => canRemember.value && props.request.tool_name === 'mcp__google',
)

interface DiffPart {
  before: string
  after: string
}
const diffParts = computed<DiffPart[]>(() => {
  const name = props.request.tool_name
  const inp = input.value
  if (name === 'Edit') {
    const before = str(inp['old_string'])
    const after = str(inp['new_string'])
    if (before || after) return [{ before, after }]
  }
  if (name === 'MultiEdit' && Array.isArray(inp['edits'])) {
    return (inp['edits'] as unknown[])
      .map((e) => asObject(e))
      .map((e) => ({ before: str(e['old_string']), after: str(e['new_string']) }))
      .filter((d) => d.before || d.after)
  }
  if (name === 'Write') {
    const after = str(inp['content'])
    if (after) return [{ before: '', after }]
  }
  return []
})
const hasDiff = computed(() => diffParts.value.length > 0)

const commandPreview = computed(() => {
  const inp = input.value
  for (const k of ['command', 'url', 'pattern', 'query']) {
    if (typeof inp[k] === 'string') return inp[k] as string
  }
  return ''
})

const inputPreview = computed(() => {
  const inp = props.request.tool_input
  if (inp == null) return ''
  if (typeof inp === 'string') return inp
  try {
    return JSON.stringify(inp, null, 2)
  } catch {
    return String(inp)
  }
})
</script>

<template>
  <div
    class="flex min-h-0 flex-col bg-card"
    :class="[
      inbox ? 'rounded-lg border border-border border-l-2' : 'h-full border-t-2',
      inbox
        ? isQuestions ? 'border-l-info/70' : 'border-l-warning/70'
        : isQuestions ? 'border-t-info/70' : 'border-t-warning/70',
    ]"
    role="dialog"
    :aria-label="isQuestions ? t('permission.controller.questionAria') : t('permission.controller.requestAria')"
  >
    <div class="flex items-start gap-2.5 border-b border-border shrink-0" :class="inbox ? 'px-3 py-2.5' : 'px-4 py-3'">
      <component
        :is="isQuestions ? HelpCircle : hasDiff ? FileEdit : ShieldAlert"
        class="h-5 w-5 mt-0.5 shrink-0"
        :class="isQuestions ? 'text-info' : 'text-warning'"
      />
      <div class="flex-1 min-w-0">
        <h2 class="text-sm font-medium text-foreground">
          {{ isQuestions ? t('permission.controller.questionTitle') : t('permission.controller.requestTitle') }}
        </h2>
        <button
          v-if="inbox && context"
          type="button"
          class="flex w-full items-center gap-0.5 text-left text-xs text-muted-foreground mt-0.5 hover:text-foreground cursor-pointer"
          @click="emit('open')"
        >
          <span class="truncate">{{ context }}</span>
          <ChevronRight class="h-3 w-3 shrink-0" />
        </button>
        <p v-else class="text-xs text-muted-foreground mt-0.5">
          <template v-if="isQuestions">{{ t('permission.controller.questionHint') }}</template>
          <template v-else>
            {{ t('permission.controller.requestHint') }}
          </template>
        </p>
      </div>
    </div>

    <!-- AskUserQuestion: structured options (single/multi select + Other). -->
    <div
      v-if="isQuestions"
      class="flex-1 min-h-0 space-y-4 overflow-auto"
      :class="inbox ? 'px-3 py-3 max-h-[50dvh]' : 'px-4 py-4'"
    >
      <div v-for="(q, qi) in questions" :key="qi" class="space-y-2">
        <div class="flex items-center gap-2 flex-wrap">
          <span
            v-if="q.header"
            class="text-2xs uppercase tracking-wider rounded bg-info/15 text-info px-1.5 py-0.5"
            >{{ q.header }}</span
          >
          <span v-if="q.options.length" class="text-2xs uppercase tracking-wider text-muted-foreground">
            {{ q.multiSelect ? t('permission.selectAll') : t('permission.selectOne') }}
          </span>
        </div>
        <p class="text-sm font-medium text-foreground">{{ q.question }}</p>
        <div class="space-y-1.5">
          <button
            v-for="(opt, oi) in q.options"
            :key="oi"
            type="button"
            class="w-full text-left rounded-md border px-3 py-2 transition-colors"
            :class="
              isSelected(qi, opt.label)
                ? 'border-primary bg-primary/10'
                : 'border-border bg-foreground/5 hover:bg-foreground/10'
            "
            @click="toggleOption(qi, opt.label)"
          >
            <div class="flex items-start gap-2.5">
              <Checkbox
                indicator
                class="mt-0.5"
                :model-value="isSelected(qi, opt.label)"
                :round="!q.multiSelect"
              />
              <span class="min-w-0 flex-1">
                <span class="block text-sm text-foreground">{{ opt.label }}</span>
                <span v-if="opt.description" class="block text-xs text-muted-foreground mt-0.5">
                  {{ opt.description }}
                </span>
              </span>
            </div>
          </button>
          <input
            v-if="showOther(q)"
            v-model="other[qi]"
            :type="q.isSecret ? 'password' : 'text'"
            :autocomplete="q.isSecret ? 'off' : undefined"
            :placeholder="otherLabel(q)"
            :aria-label="otherLabel(q)"
            class="w-full rounded-md border border-border bg-foreground/5 px-3 py-2 text-sm text-foreground placeholder:text-muted-foreground focus:border-primary focus:outline-none"
          />
        </div>
      </div>
    </div>

    <!-- Generic tool permission. -->
    <div
      v-else
      class="flex-1 min-h-0 space-y-3 overflow-auto"
      :class="inbox ? 'px-3 py-3 max-h-[40dvh]' : 'px-4 py-4'"
    >
      <div class="flex items-center gap-2 flex-wrap">
        <span class="text-2xs uppercase tracking-wider text-muted-foreground">{{ t('permission.tool') }}</span>
        <span class="font-mono text-sm text-primary">{{ request.tool_name }}</span>
        <span v-if="filePath" class="font-mono text-xs text-muted-foreground truncate">{{ filePath }}</span>
      </div>
      <span v-if="request.cwd" class="block font-mono text-2xs text-muted-foreground truncate">
        cwd: {{ request.cwd }}
      </span>

      <div v-if="hasDiff" class="space-y-3">
        <DiffView v-for="(part, i) in diffParts" :key="i" :before="part.before" :after="part.after" />
      </div>

      <div
        v-else-if="commandPreview"
        class="rounded-md bg-foreground/5 border border-border px-3 py-2"
      >
        <div class="text-2xs uppercase tracking-wider text-muted-foreground mb-1">{{ t('permission.commandTarget') }}</div>
        <pre class="text-xs font-mono text-foreground whitespace-pre-wrap break-words">{{ commandPreview }}</pre>
      </div>

      <details class="rounded-md bg-foreground/5 border border-border">
        <summary class="px-3 py-2 text-xs text-muted-foreground cursor-pointer select-none">{{ t('permission.fullInput') }}</summary>
        <pre class="px-3 pb-2 text-2xs font-mono text-foreground/70 whitespace-pre-wrap break-words max-h-80 overflow-auto">{{ inputPreview }}</pre>
      </details>

      <p v-if="broadRememberWarning" class="text-2xs text-warning">
        {{ t('permission.broadScopeWarning') }}
      </p>
    </div>

    <!-- AskUserQuestion submits `answers` (with allow_once). Other tools: an
         explicit scope on every decision. -->
    <div v-if="isQuestions" class="border-t border-border shrink-0 flex flex-col gap-2 sm:flex-row sm:justify-end" :class="inbox ? 'px-3 py-2.5' : 'px-4 py-3'">
      <Button size="md" variant="destructive" class="w-full sm:w-auto" @click="emit('decide', 'deny_once')">
        <X class="h-4 w-4" /> {{ t('permission.controller.cancel') }}
      </Button>
      <Button size="md" variant="primary" :disabled="!canSubmit" class="w-full sm:w-auto" @click="submitAnswers">
        <Check class="h-4 w-4" /> {{ t('permission.submit') }}
      </Button>
    </div>

    <!-- Inbox: Deny | Allow, with Always on its own row so a finger sliding
         down a row never creates a standing rule; Deny always sits behind ⋯
         (under Deny, not Allow) and needs a second tap. -->
    <div v-else-if="inbox" class="px-3 py-2.5 border-t border-border shrink-0 flex flex-col gap-2">
      <div class="grid grid-cols-2 gap-2">
        <Button size="md" variant="destructive" class="w-full" @click="emit('decide', 'deny_once')">
          <X class="h-4 w-4" /> {{ t('permission.deny') }}
        </Button>
        <Button size="md" variant="primary" class="w-full" @click="emit('decide', 'allow_once')">
          <Check class="h-4 w-4" /> {{ t('permission.allow') }}
        </Button>
      </div>
      <div v-if="canRemember" class="flex gap-2">
        <DropdownMenu align="left" prefer="above">
          <template #trigger>
            <Button
              size="icon-lg"
              variant="outline"
              :title="t('permission.controller.moreActions')"
              :aria-label="t('permission.controller.moreActions')"
            >
              <MoreHorizontal class="h-4 w-4" />
            </Button>
          </template>
          <DropdownItem variant="destructive" :title="t('permission.denyAlwaysTitle')" @click="emit('decide', 'deny_always')">
            <Ban class="h-4 w-4" /> {{ t('permission.denyAlways') }}
          </DropdownItem>
        </DropdownMenu>
        <Button
          size="md"
          variant="outline"
          class="min-w-0 flex-1"
          :title="t('permission.allowAlwaysTitle')"
          @click="emit('decide', 'allow_always')"
        >
          <CheckCheck class="h-4 w-4 shrink-0" />
          <span class="truncate">{{ t('permission.controller.allowAlwaysFor', { tool: request.tool_name }) }}</span>
        </Button>
      </div>
    </div>

    <!-- Session: the two everyday answers, with Always on its own row so it is
         never hit by accident. -->
    <div v-else class="px-4 py-3 border-t border-border shrink-0 flex flex-col gap-2">
      <div class="grid grid-cols-2 gap-2 sm:flex sm:justify-end">
        <Button size="md" variant="destructive" class="w-full sm:w-auto" @click="emit('decide', 'deny_once')">
          <X class="h-4 w-4" /> {{ t('permission.deny') }}
        </Button>
        <Button size="md" variant="primary" class="w-full sm:w-auto" @click="emit('decide', 'allow_once')">
          <Check class="h-4 w-4" /> {{ t('permission.allow') }}
        </Button>
      </div>
      <Button
        v-if="canRemember"
        size="md"
        variant="outline"
        class="w-full min-w-0"
        :title="t('permission.allowAlwaysTitle')"
        @click="emit('decide', 'allow_always')"
      >
        <CheckCheck class="h-4 w-4 shrink-0" />
        <span class="truncate">{{ t('permission.controller.allowAlwaysFor', { tool: request.tool_name }) }}</span>
      </Button>
    </div>
  </div>
</template>
