<script setup lang="ts">
// Library › Skills / Rules: the skill or rule changes (`kind`) an agent asked for in a
// session nobody watched (lib/skillProposals). Hidden while none waits. A row opens the change with its diff
// against the current file; Approve applies it, Reject drops it. A remote desktop sees
// the list but approves on this machine only (local-only commands).
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, ChevronRight, ShieldAlert } from 'lucide-vue-next'
import { Badge, Banner, Button, CountPill, Modal } from '@/components/ui'
import DiffView from '@/components/DiffView.vue'
import { invoke } from '@/lib/tauri'
import { isRemoteMode } from '@/lib/ipc/remote'
import { useToast } from '@/composables/useToast'
import {
  CMD_SKILL_PROPOSALS_LIST,
  CMD_SKILL_PROPOSAL_APPROVE,
  CMD_SKILL_PROPOSAL_REJECT,
  proposalActionKey,
  proposalDiff,
  proposalFields,
  proposalFile,
  proposalSkill,
  proposalsOfKind,
  type SkillProposal,
  type SkillProposalApproved,
  type SkillProposalKind,
} from '@/lib/skillProposals'

const props = defineProps<{ kind: SkillProposalKind }>()
const emit = defineEmits<{ applied: [] }>()
const { t } = useI18n()
const { toast } = useToast()
const remote = isRemoteMode()

const all = ref<SkillProposal[]>([])
const proposals = computed(() => proposalsOfKind(all.value, props.kind))
const open = ref(true)
const openId = ref<string | null>(null)
const busy = ref(false)
const selected = computed(() => proposals.value.find((p) => p.id === openId.value) ?? null)
const diff = computed(() => (selected.value ? proposalDiff(selected.value) : null))

async function load() {
  try {
    all.value = await invoke<SkillProposal[]>(CMD_SKILL_PROPOSALS_LIST)
  } catch (e) {
    console.warn('skill_proposals_list failed', e)
  }
}

async function decide(approve: boolean) {
  const p = selected.value
  if (!p || busy.value) return
  busy.value = true
  try {
    if (approve) {
      const out = await invoke<SkillProposalApproved>(CMD_SKILL_PROPOSAL_APPROVE, { id: p.id })
      const skill = proposalSkill(p)
      if (out.failures.length) toast.info(t('library.proposals.approvedWithFailures', { skill, projects: out.failures.join('; ') }))
      else toast.success(t('library.proposals.approved', { skill }))
      emit('applied')
    } else {
      await invoke(CMD_SKILL_PROPOSAL_REJECT, { id: p.id })
      toast.success(t('library.proposals.rejected'))
    }
    openId.value = null
  } catch (e) {
    toast.error(String(e))
  } finally {
    busy.value = false
    await load()
  }
}

// An agent may propose while the Library is open in another window: re-read on focus.
onMounted(() => {
  void load()
  window.addEventListener('focus', load)
})
onBeforeUnmount(() => window.removeEventListener('focus', load))
</script>

<template>
  <div v-if="proposals.length" class="mt-2 rounded-md border border-warning/40 bg-warning/5">
    <button
      type="button"
      class="flex w-full items-center gap-1.5 px-2 py-1.5 text-left text-xs font-medium"
      :aria-expanded="open"
      :title="t('library.proposals.hint')"
      @click="open = !open"
    >
      <component :is="open ? ChevronDown : ChevronRight" class="h-3.5 w-3.5 shrink-0" />
      <ShieldAlert class="h-3.5 w-3.5 shrink-0 text-warning" />
      <span class="min-w-0 flex-1 truncate">{{ t('library.proposals.title') }}</span>
      <CountPill tone="warning">{{ proposals.length }}</CountPill>
    </button>
    <ul v-if="open" class="max-h-56 overflow-y-auto border-t border-warning/30">
      <li v-for="p in proposals" :key="p.id">
        <button
          type="button"
          class="flex w-full flex-col gap-0.5 px-2 py-1.5 text-left hover:bg-accent/60"
          @click="openId = p.id"
        >
          <span class="flex min-w-0 items-center gap-1.5">
            <Badge size="xs" tone="warning" class="shrink-0">{{ t(proposalActionKey(p)) }}</Badge>
            <span class="min-w-0 truncate font-mono text-xs">{{ proposalSkill(p) }}</span>
          </span>
          <span class="truncate text-2xs text-muted-foreground">
            {{ p.run_title ? t('library.proposals.fromRun', { title: p.run_title }) : t('library.proposals.runGone') }}
          </span>
        </button>
      </li>
    </ul>

    <Modal
      :open="!!selected"
      size="xl"
      scroll-body
      :title="selected ? t('library.proposals.dialogTitle', { action: t(proposalActionKey(selected)), skill: proposalSkill(selected) }) : ''"
      @close="openId = null"
    >
      <div v-if="selected" class="space-y-3 p-4 text-sm">
        <p class="text-xs text-muted-foreground">
          {{ selected.run_title ? t('library.proposals.fromRun', { title: selected.run_title }) : t('library.proposals.runGone') }}
          · {{ t('library.proposals.hint') }}
        </p>
        <dl v-if="proposalFields(selected).length" class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs">
          <template v-for="[field, value] in proposalFields(selected)" :key="field">
            <dt class="text-muted-foreground">{{ t(`library.proposals.field.${field}`) }}</dt>
            <dd class="break-words">{{ value }}</dd>
          </template>
        </dl>
        <div v-if="diff">
          <p class="mb-1 font-mono text-2xs text-muted-foreground">{{ proposalFile(selected) }}</p>
          <DiffView :before="diff.before" :after="diff.after" />
        </div>
        <p v-else class="text-xs text-muted-foreground">{{ t('library.proposals.noDiff') }}</p>
        <Banner v-if="remote" tone="info">{{ t('library.proposals.desktopOnly') }}</Banner>
      </div>
      <template v-if="!remote" #footer>
        <Button variant="ghost" size="sm" :disabled="busy" @click="decide(false)">{{ t('library.proposals.reject') }}</Button>
        <Button size="sm" :disabled="busy" @click="decide(true)">{{ t('library.proposals.approve') }}</Button>
      </template>
    </Modal>
  </div>
</template>
