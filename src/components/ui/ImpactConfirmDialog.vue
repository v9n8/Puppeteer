<script setup lang="ts">
// Global impact-confirm host. Mount once (in App.vue); opened from anywhere via
// useImpactConfirm().confirmImpact() (or showAppliedImpact() for a read-only list).
// Lists, per project, what the operation will move, clear or pause, so the user
// agrees to exactly what the backend then applies.
import { computed, nextTick, ref, watch, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowRight, Ban, Eraser, Info, Pause, Unlink } from 'lucide-vue-next'
import { Banner, Button, Modal, Spinner } from '@/components/ui'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { useProjectsStore } from '@/stores/projects'
import { actionKey, capItems, groupByProject, IMPACT_MAX_ROWS, type ImpactActionType, type ImpactItem } from '@/lib/impactPlan'

const { t } = useI18n()
const { state, agree, cancel } = useImpactConfirm()
const projects = useProjectsStore()

const ICONS: Record<ImpactActionType, Component> = {
  move: ArrowRight,
  clear: Eraser,
  unbind: Unlink,
  pause: Pause,
  refuse: Ban,
  notice: Info,
}

const plan = computed(() => state.plan)
const title = computed(() => {
  const target = plan.value?.target_label ?? ''
  return state.opLabel ? t('impact.title', { op: state.opLabel, target }) : target
})
// Only Close: nothing to decide (a read-only list) or nothing allowed (blocked).
const closeOnly = computed(() => state.mode === 'view' || !!plan.value?.blocked)
const capped = computed(() =>
  plan.value
    ? capItems(groupByProject(plan.value, (id) => projects.projects.find((p) => p.id === id)?.name), IMPACT_MAX_ROWS)
    : { groups: [], hidden: 0 },
)

function reasonOf(item: ImpactItem): string | null {
  return item.action.type === 'refuse' || item.action.type === 'notice' ? t(item.action.reason_key, item.params) : null
}

const blockedReasons = computed(() => {
  if (!plan.value?.blocked) return []
  return [...new Set(plan.value.items.filter((i) => i.action.type === 'refuse').map((i) => reasonOf(i) ?? ''))]
})

function rowText(item: ImpactItem): string {
  const move = item.action.type === 'move' ? { from: item.action.from, to: item.action.to } : {}
  return t(item.detail_key ?? actionKey(item), { label: item.label, ...move, ...item.params })
}

// The safe choice has focus whenever the dialog is waiting on the user (on open
// and after a re-preview), so Enter cancels, or closes when that is all it can do.
const cancelBtn = ref<{ $el?: HTMLElement } | null>(null)
const closeBtn = ref<{ $el?: HTMLElement } | null>(null)
watch(
  () => state.open && !state.busy,
  async (waiting) => {
    if (!waiting) return
    await nextTick()
    ;(closeOnly.value ? closeBtn : cancelBtn).value?.$el?.focus()
  },
)
</script>

<template>
  <Modal :open="state.open" :title="title" size="md" scroll-body :closable="!state.busy" @close="cancel">
    <div v-if="plan" class="flex flex-col gap-3 px-4 py-4">
      <p v-if="state.mode === 'confirm'" class="text-sm text-muted-foreground">
        {{ t('impact.lead', { n: plan.items.length }, plan.items.length) }}
      </p>
      <Banner v-if="state.changed" tone="warning">
        <p>{{ t('impact.changed') }}</p>
        <p v-if="plan.items.length === 0">{{ t('impact.noneLeft') }}</p>
      </Banner>
      <Banner v-if="plan.blocked" tone="destructive">
        <p>{{ t('impact.blocked') }}</p>
        <ul class="mt-1 list-disc pl-4">
          <li v-for="reason in blockedReasons" :key="reason">{{ reason }}</li>
        </ul>
      </Banner>
      <section v-for="group in capped.groups" :key="group.projectId ?? ''" class="flex flex-col gap-1">
        <h4 class="text-2xs font-medium text-muted-foreground">
          {{ group.projectId === null ? t('impact.wholeApp') : group.name ?? t('impact.unknownProject') }}
        </h4>
        <ul class="flex flex-col gap-1 rounded-md bg-muted px-3 py-2">
          <li v-for="(item, index) in group.items" :key="`${item.kind}:${item.id}:${item.action.type}:${index}`" class="flex items-start gap-2 text-xs">
            <component
              :is="ICONS[item.action.type]"
              class="mt-0.5 h-3.5 w-3.5 shrink-0"
              :class="item.action.type === 'refuse' ? 'text-destructive' : 'text-muted-foreground'"
            />
            <div class="min-w-0 [overflow-wrap:anywhere]">
              <p>{{ rowText(item) }}</p>
              <p v-if="reasonOf(item)" class="text-2xs text-muted-foreground">{{ reasonOf(item) }}</p>
            </div>
          </li>
        </ul>
      </section>
      <p v-if="capped.hidden > 0" class="text-2xs text-muted-foreground">
        {{ t('impact.more', { n: capped.hidden }, capped.hidden) }}
      </p>
      <p v-if="plan.restore_note" class="text-2xs text-muted-foreground">{{ t('impact.restoreNote') }}</p>
    </div>
    <template #footer>
      <div class="flex w-full flex-wrap justify-end gap-2">
        <Button v-if="closeOnly" ref="closeBtn" variant="outline" @click="cancel">{{ t('common.close') }}</Button>
        <template v-else>
          <Button ref="cancelBtn" variant="outline" :disabled="state.busy" @click="cancel">{{ t('common.cancel') }}</Button>
          <Button :variant="state.danger ? 'destructive' : 'primary'" :disabled="state.busy" @click="agree">
            <Spinner v-if="state.busy" class="mr-1.5" />
            {{ t('impact.agree') }}
          </Button>
        </template>
      </div>
    </template>
  </Modal>
</template>
