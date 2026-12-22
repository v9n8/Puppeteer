<script setup lang="ts">
// The commit dialog (TU-05), mounted once in App.vue and opened for a Session
// (Changed files header, Session menu). Compose: the changed files (all
// checked), an AI-drafted message the user can edit or rewrite, the remote,
// the account that will push, and three actions. Nothing is committed,
// pushed or created before one is clicked. A push from the default branch
// asks first; a PR (GitHub only) gets a drafted title and body to edit.
// git's output (a hook, a rejected push) is shown as plain text.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { GitBranch, RefreshCw, Sparkles } from 'lucide-vue-next'
import { AppSelect, Button, Checkbox, Input, Modal, Spinner, Textarea } from '@/components/ui'
import { errorText } from '@/lib/featureGate'
import { enterUnlessIme } from '@/lib/imeKey'
import {
  accountsFor,
  actionsFor,
  applyDraft,
  canCommit,
  canCreatePr,
  defaultAccount,
  editDraft,
  needsBranchWarning,
  newDraftField,
  startDraft,
  validBranchName,
  type ShipAction,
  type ShipInfo,
  type TraceHit,
} from '@/lib/gitShip'
import { shipApi, useShipDialog } from './useShipDialog'

type Stage = 'loading' | 'compose' | 'branch' | 'working' | 'pr' | 'done'

const { t } = useI18n()
const { runId, close } = useShipDialog()

const stage = ref<Stage>('loading')
const info = ref<ShipInfo | null>(null)
const checked = ref(new Set<string>())
const draft = ref(newDraftField())
const drafting = ref(false)
const remoteName = ref('')
const accountId = ref('')
const action = ref<ShipAction>('commit')
const allowDefault = ref(false)
const branchName = ref('')
const step = ref('')
const error = ref<string | null>(null)
const output = ref<string | null>(null)
const hits = ref<TraceHit[]>([])
const committed = ref<string | null>(null)
const pushed = ref(false)
const pr = ref({ title: '', body: '', base: '', templateUsed: false })
const prUrl = ref<string | null>(null)

const open = computed(() => runId.value !== null)
const remote = computed(() => info.value?.remotes.find((r) => r.name === remoteName.value) ?? null)
const actions = computed(() => actionsFor(remote.value))
const accounts = computed(() => accountsFor(info.value?.accounts ?? [], remote.value))
const account = computed(() => accounts.value.find((a) => a.id === accountId.value) ?? null)
const needsAccount = computed(() => remote.value?.transport === 'https')
const showAccount = computed(() => needsAccount.value || !!remote.value?.pr_supported)
const prReady = computed(() => canCreatePr(info.value?.accounts ?? [], remote.value, accountId.value))
const message = computed({
  get: () => draft.value.text,
  set: (v: string) => { draft.value = editDraft(draft.value, v) },
})
const remoteOptions = computed(() => (info.value?.remotes ?? []).map((r) => ({ value: r.name, label: r.name, description: r.url })))
const accountOptions = computed(() => accounts.value.map((a) => ({
  value: a.id,
  label: a.label,
  isDefault: a.is_default,
  description: a.has_token ? undefined : t('gitShip.noToken'),
})))
const pushBlocked = computed(() => needsAccount.value && !account.value?.has_token)
const ACTION_KEYS: Record<ShipAction, string> = { commit: 'gitShip.actionCommit', push: 'gitShip.actionPush', pr: 'gitShip.actionPr' }

function reset() {
  stage.value = 'loading'
  info.value = null
  draft.value = newDraftField()
  drafting.value = false
  allowDefault.value = false
  branchName.value = ''
  error.value = null
  output.value = null
  hits.value = []
  committed.value = null
  pushed.value = false
  prUrl.value = null
}

async function load(id: string) {
  reset()
  try {
    const got = await shipApi.info(id)
    if (id !== runId.value) return
    info.value = got
    if (!got) {
      error.value = t('gitShip.notRepo')
      stage.value = 'done'
      return
    }
    checked.value = new Set(got.files.map((f) => f.path))
    remoteName.value = got.selected_remote ?? got.remotes[0]?.name ?? ''
    accountId.value = defaultAccount(got.accounts, remote.value) ?? ''
    stage.value = 'compose'
    if (got.files.length) void requestDraft()
  } catch (e) {
    if (id !== runId.value) return
    error.value = errorText(e, t)
    stage.value = 'done'
  }
}

watch(runId, (id) => { if (id) void load(id) })
watch(remoteName, () => { accountId.value = defaultAccount(info.value?.accounts ?? [], remote.value) ?? '' })

async function requestDraft() {
  const id = runId.value
  if (!id) return
  const started = startDraft(draft.value)
  draft.value = started.field
  drafting.value = true
  error.value = null
  try {
    const text = await shipApi.draftMessage(id, [...checked.value])
    if (id === runId.value) draft.value = applyDraft(draft.value, started.req, text)
  } catch (e) {
    if (id === runId.value && started.req === draft.value.req) error.value = t('gitShip.draftFailed', { error: errorText(e, t) })
  } finally {
    if (started.req === draft.value.req) drafting.value = false
  }
}

function toggle(path: string, on: boolean) {
  const next = new Set(checked.value)
  if (on) next.add(path)
  else next.delete(path)
  checked.value = next
}

function showHits(list: TraceHit[]) {
  hits.value = list
  error.value = t('gitShip.aiTrace')
}

async function start(chosen: ShipAction) {
  if (!info.value) return
  action.value = chosen
  error.value = null
  output.value = null
  hits.value = []
  if (!committed.value && needsBranchWarning(info.value, chosen) && !allowDefault.value) {
    branchName.value = ''
    stage.value = 'branch'
    return
  }
  await ship()
}

async function createBranch() {
  const id = runId.value
  if (!id || !validBranchName(branchName.value.trim())) return
  stage.value = 'working'
  step.value = t('gitShip.stepBranch')
  try {
    await shipApi.createBranch(id, branchName.value.trim())
    if (info.value) info.value = { ...info.value, branch: branchName.value.trim(), is_default_branch: false, upstream: null }
    await ship()
  } catch (e) {
    error.value = errorText(e, t)
    stage.value = 'branch'
  }
}

async function pushAnyway() {
  allowDefault.value = true
  await ship()
}

/** Commit (unless done), then push and draft the PR as the action asks. */
async function ship() {
  const id = runId.value
  if (!id) return
  stage.value = 'working'
  try {
    if (!committed.value) {
      step.value = t('gitShip.stepCommit')
      const res = await shipApi.commit(id, [...checked.value], draft.value.text)
      if (res.kind === 'hook_failed') {
        output.value = res.output
        error.value = t('gitShip.commitRefused')
        stage.value = 'compose'
        return
      }
      if (res.kind === 'ai_trace') {
        showHits(res.hits)
        stage.value = 'compose'
        return
      }
      committed.value = res.short
    }
    if (action.value === 'commit') {
      stage.value = 'done'
      return
    }
    if (!pushed.value) {
      step.value = t('gitShip.stepPush')
      const res = await shipApi.push(id, remoteName.value, needsAccount.value ? accountId.value : null, allowDefault.value)
      if (res.kind === 'failed') {
        output.value = res.output
        error.value = t('gitShip.pushFailed')
        stage.value = 'done'
        return
      }
      pushed.value = true
    }
    if (action.value === 'pr') await draftPr(id)
    else stage.value = 'done'
  } catch (e) {
    error.value = errorText(e, t)
    stage.value = committed.value ? 'done' : 'compose'
  }
}

async function draftPr(id: string) {
  step.value = t('gitShip.stepDraftPr')
  try {
    const d = await shipApi.draftPr(id, remoteName.value)
    pr.value = { title: d.title, body: d.body, base: d.base, templateUsed: d.template_used }
  } catch (e) {
    error.value = t('gitShip.draftFailed', { error: errorText(e, t) })
    pr.value = { title: '', body: '', base: info.value?.default_branch ?? '', templateUsed: false }
  }
  stage.value = 'pr'
}

async function createPr() {
  const id = runId.value
  if (!id || !pr.value.title.trim()) return
  hits.value = []
  if (!prReady.value) {
    error.value = t('gitShip.noGithubAccount')
    return
  }
  error.value = null
  stage.value = 'working'
  step.value = t('gitShip.stepCreatePr')
  try {
    const res = await shipApi.createPr(id, remoteName.value, accountId.value, pr.value.title, pr.value.body, pr.value.base)
    if (res.kind === 'created') {
      prUrl.value = res.url
      stage.value = 'done'
      return
    }
    if (res.kind === 'ai_trace') showHits(res.hits)
    else error.value = res.message
  } catch (e) {
    error.value = errorText(e, t)
  }
  stage.value = 'pr'
}

function openPr() {
  if (prUrl.value) void openUrl(prUrl.value).catch((e) => { error.value = errorText(e, t) })
}
</script>

<template>
  <Modal :open="open" :title="t('gitShip.title')" size="lg" :dismiss-on-overlay="stage !== 'working'" :closable="stage !== 'working'" @close="close">
    <div class="flex flex-col gap-3 p-4 text-sm">
      <div v-if="stage === 'loading' || stage === 'working'" class="flex items-center gap-2 text-muted-foreground">
        <Spinner size="md" aria-hidden="true" />
        <span>{{ stage === 'loading' ? t('gitShip.loading') : step }}</span>
      </div>

      <template v-if="stage === 'compose' && info">
        <div class="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
          <span class="inline-flex items-center gap-1"><GitBranch class="h-3.5 w-3.5" aria-hidden="true" />{{ info.branch ?? t('gitShip.detached') }}</span>
          <span v-if="info.is_default_branch">{{ t('gitShip.onDefault') }}</span>
        </div>
        <div>
          <div class="mb-1 text-xs font-medium">{{ t('gitShip.files', { n: checked.size, total: info.files.length }) }}</div>
          <p v-if="!info.files.length" class="text-xs text-muted-foreground">{{ t('gitShip.noChanges') }}</p>
          <ul v-else class="max-h-40 overflow-auto rounded-md border border-border p-1">
            <li v-for="f in info.files" :key="f.path">
              <label class="flex cursor-pointer items-center gap-2 rounded px-1.5 py-0.5 hover:bg-accent">
                <Checkbox :model-value="checked.has(f.path)" :label="f.path" @update:model-value="(v: boolean) => toggle(f.path, v)" />
                <span class="truncate font-mono text-xs" :title="f.old_path ? `${f.old_path} → ${f.path}` : f.path">{{ f.path }}</span>
              </label>
            </li>
          </ul>
          <p class="mt-1 text-2xs text-muted-foreground">{{ t('gitShip.wholeFiles') }}</p>
        </div>
        <div>
          <div class="mb-1 flex items-center gap-2">
            <span class="text-xs font-medium">{{ t('gitShip.message') }}</span>
            <Sparkles v-if="drafting" class="h-3.5 w-3.5 animate-pulse text-muted-foreground" :aria-label="t('gitShip.drafting')" />
            <Button variant="ghost" size="xs" class="ml-auto" :disabled="drafting || !checked.size" @click="requestDraft">
              <RefreshCw class="h-3.5 w-3.5" aria-hidden="true" />{{ t('gitShip.rewrite') }}
            </Button>
          </div>
          <Textarea v-model="message" rows="5" class="font-mono text-xs" :placeholder="drafting ? t('gitShip.drafting') : t('gitShip.messagePlaceholder')" />
        </div>
        <div class="grid grid-cols-2 gap-2">
          <label class="flex flex-col gap-1 text-xs">
            <span class="font-medium">{{ t('gitShip.remote') }}</span>
            <AppSelect v-if="remoteOptions.length" v-model="remoteName" :options="remoteOptions" :aria-label="t('gitShip.remote')" />
            <span v-else class="text-muted-foreground">{{ t('gitShip.noRemote') }}</span>
            <span v-if="remote" class="truncate text-2xs text-muted-foreground" :title="remote.url">{{ remote.url }}</span>
          </label>
          <label v-if="showAccount" class="flex flex-col gap-1 text-xs">
            <span class="font-medium">{{ t(needsAccount ? 'gitShip.account' : 'gitShip.prAccount') }}</span>
            <AppSelect v-if="accountOptions.length" v-model="accountId" :options="accountOptions" :aria-label="t(needsAccount ? 'gitShip.account' : 'gitShip.prAccount')" />
            <span v-else class="text-muted-foreground">{{ t(remote?.pr_supported ? 'gitShip.noGithubAccount' : 'gitShip.noAccount') }}</span>
            <span v-if="!needsAccount" class="text-2xs text-muted-foreground">{{ t('gitShip.sshAgent') }}</span>
          </label>
          <span v-else-if="remote?.transport === 'ssh'" class="self-end text-2xs text-muted-foreground">{{ t('gitShip.sshAgent') }}</span>
        </div>
        <p v-if="remote && !remote.pr_supported" class="text-2xs text-muted-foreground">{{ t('gitShip.prNotSupported') }}</p>
      </template>

      <template v-if="stage === 'branch' && info">
        <p>{{ t('gitShip.defaultWarning', { branch: info.branch ?? '' }) }}</p>
        <label class="flex flex-col gap-1 text-xs">
          <span class="font-medium">{{ t('gitShip.newBranch') }}</span>
          <Input v-model="branchName" class="font-mono" placeholder="feature/my-change" @keydown.enter="enterUnlessIme($event, createBranch)" />
          <span v-if="branchName.trim() && !validBranchName(branchName.trim())" class="text-destructive">{{ t('gitShip.badBranch') }}</span>
        </label>
      </template>

      <template v-if="stage === 'pr'">
        <label class="flex flex-col gap-1 text-xs">
          <span class="font-medium">{{ t('gitShip.prTitle') }}</span>
          <Input v-model="pr.title" />
        </label>
        <label class="flex flex-col gap-1 text-xs">
          <span class="font-medium">{{ t('gitShip.prBody') }}<span v-if="pr.templateUsed" class="ml-2 font-normal text-muted-foreground">{{ t('gitShip.templateUsed') }}</span></span>
          <Textarea v-model="pr.body" rows="10" class="font-mono text-xs" />
        </label>
        <label class="flex flex-col gap-1 text-xs">
          <span class="font-medium">{{ t('gitShip.prBase') }}</span>
          <Input v-model="pr.base" class="font-mono" />
        </label>
      </template>

      <template v-if="stage === 'done'">
        <p v-if="committed">{{ t('gitShip.committed', { sha: committed }) }}</p>
        <p v-if="pushed">{{ t('gitShip.pushed', { remote: remoteName, branch: info?.branch ?? '' }) }}</p>
        <p v-if="prUrl">
          {{ t('gitShip.prCreated') }}
          <button type="button" class="text-primary underline" @click="openPr">{{ prUrl }}</button>
        </p>
      </template>

      <p v-if="error" class="text-xs text-destructive">{{ error }}</p>
      <pre v-if="hits.length" class="max-h-40 overflow-auto whitespace-pre-wrap rounded-md bg-muted p-2 font-mono text-2xs">{{ hits.map((h) => `${h.field}:${h.line}  ${h.text}`).join('\n') }}</pre>
      <pre v-if="output" class="max-h-56 overflow-auto whitespace-pre-wrap rounded-md bg-muted p-2 font-mono text-2xs">{{ output }}</pre>
    </div>

    <template #footer>
      <template v-if="stage === 'compose'">
        <Button v-for="a in actions" :key="a" :variant="a === 'commit' ? 'outline' : 'primary'" :disabled="!canCommit(checked, message) || (a !== 'commit' && pushBlocked) || (a === 'pr' && !prReady)" @click="start(a)">
          {{ t(ACTION_KEYS[a]) }}
        </Button>
      </template>
      <template v-else-if="stage === 'branch'">
        <Button variant="ghost" @click="stage = 'compose'">{{ t('gitShip.back') }}</Button>
        <Button variant="outline" @click="pushAnyway">{{ t('gitShip.pushAnyway', { branch: info?.branch ?? '' }) }}</Button>
        <Button :disabled="!validBranchName(branchName.trim())" @click="createBranch">{{ t('gitShip.createAndContinue') }}</Button>
      </template>
      <template v-else-if="stage === 'pr'">
        <Button :disabled="!pr.title.trim()" @click="createPr">{{ t('gitShip.createPr') }}</Button>
      </template>
      <template v-else-if="stage === 'done'">
        <Button v-if="committed && !pushed && action !== 'commit'" variant="outline" @click="ship">{{ t('gitShip.retryPush') }}</Button>
        <Button @click="close">{{ t('gitShip.close') }}</Button>
      </template>
    </template>
  </Modal>
</template>
