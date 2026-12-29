<script setup lang="ts">
// One side (Default or Minimum) of one engine in the routing table: its Model
// and Effort cells, as text in view mode and as selects in edit mode. Renders
// two <td>. A cell still to choose (CHOOSE) shows "Choose…" with the error
// border; values the other side rules out stay listed but dimmed. `locked` is a
// side that cannot hold a value ("—": a Codex Minimum without a Codex Default);
// `keep` is a Codex side while the Codex list is unknown, kept or cleared only.
// `sessionLabel` (the Codex Default only) offers an effort-only cell, "Same as the session".
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AppSelect } from '@/components/ui'
import { CODEX_SESSION, tierValue } from '@/lib/routing'
import { CHOOSE, NONE, keepLabel, selectValue, type CellName, type SideDraft } from '@/lib/routingTableEdit'

const props = defineProps<{
  editing: boolean
  side: SideDraft
  /** The empty side's label: Agent picks / No minimum / No Codex. */
  noneLabel: string
  /** `{kind} · {group}`, the start of each select's accessible name. */
  label: string
  models?: string[]
  efforts?: string[]
  disabledModels?: string[]
  disabledEfforts?: string[]
  locked?: boolean
  keep?: string[]
  /** Tooltip of the "just changed" dot; none = no dot. */
  dot?: string
  /** Label of the effort-only choice; none = not offered. */
  sessionLabel?: string
}>()

const emit = defineEmits<{ pick: [cell: CellName, value: string]; keep: [value: string] }>()

const { t } = useI18n()

const cellName = (cell: CellName) =>
  `${props.label} · ${t(cell === 'model' ? 'routing.table.columns.model' : 'routing.table.columns.effort')}`
const modelOptions = computed(() => [
  { value: NONE, label: props.noneLabel },
  ...(props.sessionLabel ? [{ value: CODEX_SESSION, label: props.sessionLabel }] : []),
  ...(props.models ?? []).map((m) => ({ value: m, label: m, disabled: props.disabledModels?.includes(m) })),
])
const effortOptions = computed(() => (props.efforts ?? []).map((e) => ({ value: e, label: e, disabled: props.disabledEfforts?.includes(e) })))
const keepValue = computed(() =>
  props.side?.model && props.side.effort ? tierValue({ model: props.side.model, effort: props.side.effort }) : '',
)
const keepOptions = computed(() => [
  { value: '', label: props.noneLabel },
  ...(props.keep ?? []).map((v) => ({ value: v, label: keepLabel(v, props.sessionLabel ?? '') })),
])

// Shown when the value matches no option: "Choose…" for a cell to choose, else
// the stored value (a model turned off while editing; the row's problem line says so).
function placeholder(cell: CellName): string {
  if (!props.side) return '—'
  const v = props.side[cell]
  return v === CHOOSE ? t('routing.table.choose') : v
}
const toChoose = (cell: CellName) => !!props.side && props.side[cell] === CHOOSE
</script>

<template>
  <template v-if="!editing || locked || (keep && !keep.length)">
    <td class="py-1 pr-2 font-mono" :class="!side && 'text-muted-foreground'">
      {{ locked ? '—' : side ? (side.model === CODEX_SESSION ? sessionLabel : side.model) : noneLabel }}<span
        v-if="dot && !locked"
        role="img"
        class="ml-1 inline-block h-1.5 w-1.5 rounded-full bg-primary align-middle"
        :title="dot"
        :aria-label="dot"
      />
    </td>
    <td class="py-1 pr-2 font-mono" :class="(!side || locked) && 'text-muted-foreground'">{{ locked ? '—' : (side?.effort ?? '—') }}</td>
  </template>
  <td v-else-if="keep" colspan="2" class="py-1 pr-2">
    <div class="w-40">
      <AppSelect
        size="xs"
        :model-value="keepValue"
        :options="keepOptions"
        :aria-label="cellName('model')"
        @update:model-value="emit('keep', $event)"
      />
    </div>
  </td>
  <template v-else>
    <td class="py-1 pr-2">
      <div class="w-40">
        <AppSelect
          size="xs"
          :model-value="selectValue(side, 'model')"
          :options="modelOptions"
          :placeholder="placeholder('model')"
          :invalid="toChoose('model')"
          :aria-label="cellName('model')"
          @update:model-value="emit('pick', 'model', $event)"
        />
      </div>
    </td>
    <td class="py-1 pr-2">
      <div class="w-24">
        <AppSelect
          size="xs"
          :model-value="side ? selectValue(side, 'effort') : ''"
          :options="effortOptions"
          :placeholder="placeholder('effort')"
          :disabled="!side || !effortOptions.length"
          :invalid="toChoose('effort')"
          :aria-label="cellName('effort')"
          @update:model-value="emit('pick', 'effort', $event)"
        />
      </div>
    </td>
  </template>
</template>
