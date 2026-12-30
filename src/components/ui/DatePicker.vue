<script setup lang="ts">
// On-brand single-date field (replaces native <input type="date">, whose popup ignores
// the app theme). v-model is a local `YYYY-MM-DD` string. The date is typed in the
// language's format (vi DD/MM/YYYY, en YYYY-MM-DD) with a live mask, or picked in the
// popover the field opens; a typed date is committed on Enter / blur. An impossible one, or one
// outside `min` / `max`, keeps the value and `invalidChange` tells the caller.
import { computed, onBeforeUnmount, ref, useAttrs, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PopoverRoot, PopoverAnchor, PopoverPortal, PopoverContent } from 'radix-vue'
import { CalendarDays, X } from 'lucide-vue-next'
import { cn } from '@/lib/utils'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { useWeekStart } from '@/composables/useWeekStart'
import { useFormFieldControl } from '@/composables/useFormFieldControl'
import { WEEKDAY_KEYS, monthOf, todayYmd, weekdayOf, type YearMonth } from '@/lib/calendarGrid'
import {
  DATE_PATTERNS, backspaceMasked, dateFieldFormat, dateSeparator, formatDateInput, inYmdRange, maskDate,
  parseDateInput,
} from '@/lib/datePickerInput'
import { controlHeight, controlSize, fieldBase, type ControlSize } from './controlStyles'
import CalendarMonth from './CalendarMonth.vue'
import * as s from './calendarStyles'

defineOptions({ inheritAttrs: false })

const props = withDefaults(defineProps<{
  modelValue: string
  /** Inclusive bounds, `YYYY-MM-DD`. */
  min?: string
  max?: string
  size?: ControlSize
  disabled?: boolean
  /** Accessible name of the field (default "Pick a date"); the visible placeholder is the format. */
  placeholder?: string
  /** Show a × that sets the value to `''` while a date is picked; an emptied field then clears too. */
  clearable?: boolean
}>(), {
  size: 'sm',
  disabled: false,
  clearable: false,
})

const emit = defineEmits<{ 'update:modelValue': [value: string]; invalidChange: [invalid: boolean, outOfRange: boolean] }>()

const { t, locale } = useI18n()
const attrs = useAttrs()
const weekStart = useWeekStart()
// Inside a FormField the input takes the label, description and state; the field label then names it.
const { field: formField, fieldAttrs, fieldInvalid } = useFormFieldControl(attrs)

const fmt = computed(() => dateFieldFormat(locale.value))
const text = ref('')
const invalid = ref(false)
// A form gates its submit on this; sync, so it lands inside the blur that failed the commit.
// A flagged text that parses failed only its bounds (`outOfRange`).
watch(invalid, (v) => emit('invalidChange', v, v && !!typed.value), { flush: 'sync' })
onBeforeUnmount(() => {
  if (invalid.value) emit('invalidChange', false, false)
})
watch([() => props.modelValue, fmt], () => {
  text.value = formatDateInput(props.modelValue, fmt.value)
  invalid.value = false
}, { immediate: true })

/** The typed text as a date, while it is complete and real. */
const typed = computed(() => parseDateInput(text.value, fmt.value))
const weekdayHint = computed(() => {
  const ymd = parseDateInput(props.modelValue, 'ymd')
  return ymd ? t(`dateTimePicker.weekdays.${WEEKDAY_KEYS[weekdayOf(ymd)]}`) : ''
})

function set(ymd: string) {
  invalid.value = false
  text.value = formatDateInput(ymd, fmt.value)
  if (ymd !== props.modelValue) emit('update:modelValue', ymd)
}

/** Invalid text stays in the field with the error; the stored value does not change. */
function commitText() {
  if (!text.value.trim()) return set(props.clearable ? '' : props.modelValue)
  const ymd = typed.value
  if (ymd && inYmdRange(ymd, props.min, props.max)) set(ymd)
  else invalid.value = true
}

// Moved bounds (End's `min` follows Start) re-check a date flagged only for them; a now-valid one is
// committed, as its blur would have. Post: a modelValue change in the same tick has reset the flag.
watch([() => props.min, () => props.max], () => {
  if (invalid.value && typed.value) commitText()
}, { flush: 'post' })

const errorText = computed(() => {
  if (!typed.value) return t('dateTimePicker.dateInvalid', { format: DATE_PATTERNS[fmt.value] })
  const day = (ymd: string) => formatDateInput(ymd, fmt.value)
  const { min, max } = props
  if (min && max) return t('dateTimePicker.dateOutOfRange.both', { min: day(min), max: day(max) })
  return min ? t('dateTimePicker.dateOutOfRange.min', { date: day(min) }) : t('dateTimePicker.dateOutOfRange.max', { date: day(max ?? '') })
})

// Tabbing back to a flagged field then reads why, not only "invalid". Appended to the caller's /
// FormField's description, and only while shown: no id points at the empty line.
const errorId = useId()
const describedBy = computed(() => {
  const own = (fieldAttrs.value['aria-describedby'] ?? attrs['aria-describedby']) as string | undefined
  if (!invalid.value) return own
  return own ? `${own} ${errorId}` : errorId
})

// ── Popover ──────────────────────────────────────────────────────────────
const open = ref(false)
useEscapeClose(open)
const month = ref<YearMonth>(monthOf(todayYmd()))
const field = ref<HTMLElement | null>(null)
const input = ref<HTMLInputElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const calendar = ref<InstanceType<typeof CalendarMonth> | null>(null)

watch(open, (isOpen) => {
  if (isOpen) {
    month.value = monthOf(typed.value || props.modelValue || todayYmd())
    return
  }
  // Esc from the grid: give focus back to the field instead of <body>.
  if (panel.value?.contains(document.activeElement)) focusField()
})

// Refocusing the field after a pick must not reopen the popover.
let quietFocus = false
function focusField() {
  quietFocus = true
  input.value?.focus()
  quietFocus = false
}

function openPopover() {
  if (!props.disabled) open.value = true
}

function onFocus() {
  if (!quietFocus) openPopover()
}

function onInput(e: Event) {
  const el = e.target as HTMLInputElement
  const masked = maskDate(el.value, fmt.value)
  el.value = masked
  text.value = masked
  invalid.value = false
  if (typed.value) month.value = monthOf(typed.value)
}

function onKeydown(e: KeyboardEvent) {
  const el = e.target as HTMLInputElement
  const sep = dateSeparator(fmt.value)
  const caretAtEnd = el.selectionStart === el.value.length && el.selectionEnd === el.selectionStart
  if (e.key === 'Backspace' && caretAtEnd && el.value.endsWith(sep)) {
    e.preventDefault()
    text.value = backspaceMasked(el.value, sep)
  } else if (e.key === 'Enter') {
    e.preventDefault()
    commitText()
    open.value = false
  } else if (e.key === 'ArrowDown') {
    e.preventDefault()
    if (open.value) calendar.value?.focusGrid()
    else openPopover()
  }
}

/** Focus moving between the field and the popover is not "leaving". */
function leaves(e: FocusEvent): boolean {
  const to = e.relatedTarget as Node | null
  return !to || !(field.value?.contains(to) || panel.value?.contains(to))
}

function onBlur(e: FocusEvent) {
  if (!leaves(e)) return
  commitText()
  open.value = false
}

function onPanelFocusOut(e: FocusEvent) {
  if (leaves(e)) commitText()
}

/** Clicks on the field itself are not "outside" the popover it anchors. */
function onInteractOutside(e: Event) {
  if (field.value?.contains(e.target as Node)) e.preventDefault()
}

function pick(ymd: string) {
  set(ymd)
  focusField()
  open.value = false
}

const inputClass = computed(() => cn(
  fieldBase, controlSize[props.size], controlHeight[props.size], 'pl-8 tabular-nums',
  props.clearable ? 'pr-12' : 'pr-8',
  invalid.value && s.fieldError,
))
</script>

<template>
  <span :class="cn('inline-flex w-40 flex-col', attrs.class as string | undefined)">
    <PopoverRoot v-model:open="open">
      <PopoverAnchor as-child>
        <span ref="field" class="relative inline-flex w-full">
          <CalendarDays class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
          <input
            ref="input"
            v-bind="{ ...attrs, class: undefined, ...fieldAttrs }"
            :value="text"
            type="text"
            inputmode="numeric"
            autocomplete="off"
            :maxlength="DATE_PATTERNS[fmt].length"
            :disabled="disabled"
            :placeholder="DATE_PATTERNS[fmt]"
            :aria-label="(attrs['aria-label'] as string | undefined) ?? (formField && !formField.state.group ? undefined : placeholder ?? t('common.date.pick'))"
            :aria-invalid="invalid || fieldInvalid || undefined"
            :aria-describedby="describedBy"
            :aria-expanded="open"
            aria-haspopup="dialog"
            :class="inputClass"
            @input="onInput"
            @keydown="onKeydown"
            @focus="onFocus"
            @click="openPopover"
            @blur="onBlur"
          />
          <span
            v-if="weekdayHint"
            :class="cn('pointer-events-none absolute top-1/2 -translate-y-1/2 text-2xs text-muted-foreground', clearable ? 'right-7' : 'right-2.5')"
          >{{ weekdayHint }}</span>
          <button
            v-if="clearable && modelValue && !disabled"
            type="button"
            :class="s.clearButton"
            :title="t('dateTimePicker.clear')"
            :aria-label="t('dateTimePicker.clear')"
            @click="set('')"
          >
            <X class="h-3.5 w-3.5" />
          </button>
        </span>
      </PopoverAnchor>
      <PopoverPortal>
        <PopoverContent
          align="start"
          :side-offset="6"
          :class="cn(s.popoverContent, 'p-0')"
          @open-auto-focus.prevent
          @close-auto-focus.prevent
          @interact-outside="onInteractOutside"
        >
          <!-- mousedown.prevent: clicking the calendar keeps focus (and the typed text) in the field. -->
          <div ref="panel" class="p-3" @mousedown.prevent @focusout="onPanelFocusOut">
            <CalendarMonth
              ref="calendar"
              v-model:month="month"
              :selected="typed || modelValue"
              :min="min"
              :max="max"
              :week-start="weekStart"
              @pick="pick"
              @today="pick(todayYmd())"
            />
          </div>
        </PopoverContent>
      </PopoverPortal>
    </PopoverRoot>
    <!-- Always rendered (empty, no height): a live region inserted with its text is often not announced. -->
    <span :id="errorId" aria-live="polite" :class="cn(s.fieldErrorText, invalid && 'mt-1')">{{ invalid ? errorText : '' }}</span>
  </span>
</template>
