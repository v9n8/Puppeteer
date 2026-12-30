<script setup lang="ts">
// Frame of one form field (DESIGN_SYSTEM.md → Forms): label above the control, a one-line hint or the
// error below it. The control in the slot (Input, Textarea, AppSelect, the pickers) injects FORM_FIELD
// and takes the ids and the invalid / required state, so screen readers read "Name, edit text, invalid,
// <error>" and no call site wires ids by hand. `group` frames several controls (a date and a time): the
// label then names the group and each control keeps its own aria-label.
import { computed, provide, reactive, ref, useId } from 'vue'
import { FORM_FIELD, fieldMessageId, type FormFieldState } from '@/lib/formFieldContext'
import InfoTip from './InfoTip.vue'

const props = withDefaults(defineProps<{
  label: string
  /** One line under the control; a longer explanation goes in `tip`. */
  hint?: string
  /** Replaces the hint, in red; the control turns invalid. Falsy = no error. */
  error?: string | null
  /** A `*` beside the label; the control carries aria-required. */
  required?: boolean
  /** Explanation in an ⓘ beside the label. */
  tip?: string
  /** Several controls in the slot. */
  group?: boolean
}>(), {
  hint: undefined,
  error: undefined,
  required: false,
  tip: undefined,
  group: false,
})

const controlId = useId()
const labelId = useId()
const hintId = useId()
const errorId = useId()

// A control given its own id reports it (useFormFieldControl), so `for` names the real element.
// It does so during its setup, which costs this field one extra render in that case only.
const claimed = ref<string>()
const labelFor = computed(() => claimed.value ?? controlId)

const state: FormFieldState = reactive({
  controlId,
  labelId,
  messageId: computed(() => fieldMessageId({ hintId, errorId }, { hint: props.hint, error: props.error })),
  invalid: computed(() => !!props.error),
  required: computed(() => props.required),
  group: computed(() => props.group),
})
provide(FORM_FIELD, { state, claimId: (id) => { claimed.value = id } })
</script>

<template>
  <div
    class="flex min-w-0 flex-col gap-1.5"
    :role="group ? 'group' : undefined"
    :aria-labelledby="group ? labelId : undefined"
  >
    <div class="flex min-w-0 items-center gap-1.5">
      <!-- Decorative icon beside the label, outside it: the field's name and `for` stay the label text. -->
      <span v-if="$slots['label-prefix']" aria-hidden="true" class="inline-flex shrink-0"><slot name="label-prefix" /></span>
      <label v-if="!group" :id="labelId" :for="labelFor" class="text-xs font-medium text-foreground">
        {{ label }}<span v-if="required" aria-hidden="true" class="ml-0.5 text-destructive">*</span>
      </label>
      <span v-else :id="labelId" class="text-xs font-medium text-foreground">
        {{ label }}<span v-if="required" aria-hidden="true" class="ml-0.5 text-destructive">*</span>
      </span>
      <InfoTip v-if="tip" :text="tip" />
      <span v-if="$slots.aside" class="ml-auto text-2xs text-muted-foreground"><slot name="aside" /></span>
    </div>
    <div class="flex min-w-0 flex-col">
      <slot />
      <p v-if="hint && !error" :id="hintId" class="mt-1 text-2xs text-muted-foreground">{{ hint }}</p>
      <!-- Always rendered (empty, no height): a live region inserted with its text is often not announced. -->
      <p :id="errorId" aria-live="polite" class="text-2xs text-destructive" :class="error && 'mt-1'">{{ error || '' }}</p>
    </div>
  </div>
</template>
