<script setup lang="ts">
// Shared button. Centralizes the many ad-hoc primary/outline/ghost button class
// combos scattered across the app so sizing + hover stay consistent everywhere.
// Pass any extra classes via `class` — they're tailwind-merged over the variant.
import { computed, getCurrentInstance, useAttrs } from 'vue'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'

defineOptions({ inheritAttrs: false })

const button = cva(
  'inline-flex items-center justify-center whitespace-nowrap rounded-sm border border-transparent font-medium transition cursor-pointer select-none focus:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:opacity-50 disabled:pointer-events-none',
  {
    variants: {
      variant: {
        primary: 'bg-primary text-primary-foreground hover:opacity-90 active:scale-[.97]',
        // Hover only swaps the fill; the border stays put.
        outline: 'border border-input bg-card text-foreground hover:bg-accent active:scale-[.97]',
        // Dashed only where the design draws an "add" button (Calendar: + Add Google account).
        dashed: 'border border-dashed border-input bg-card text-foreground hover:bg-accent active:scale-[.97]',
        ghost: 'border-0 text-foreground hover:bg-accent active:scale-[.97]',
        // Tinted by default: the warning reads before the click without shouting.
        destructive: 'bg-destructive/10 text-destructive hover:bg-destructive/15',
        // Solid red only where the design draws it (empty the Trash); every other destructive action stays tinted.
        'destructive-solid': 'bg-destructive text-destructive-foreground hover:opacity-90 active:scale-[.97]',
        'destructive-ghost': 'text-muted-foreground/60 hover:text-destructive hover:bg-destructive/10',
        subtle: 'bg-muted text-muted-foreground border border-border/60',
        // Primary-tinted and bold: a way back to something switched off ("Turn on in Features").
        tinted: 'border-primary/40 bg-primary/10 font-semibold text-primary hover:bg-primary/15 active:scale-[.97]',
      },
      size: {
        xs: 'h-7 gap-1.5 rounded-md px-2.5 text-2xs',
        /** Composer toolbar chips (the model picker's button and footer): xs height, chip radius, normal weight. */
        chip: 'h-7 gap-1.5 rounded-sm px-2 text-2xs font-normal',
        /** The same chip in a narrow composer, where only its icon and a short label stay. */
        'chip-compact': 'h-7 gap-0.5 rounded-sm px-1.5 text-2xs font-normal',
        sm: 'h-8 gap-1.5 rounded-md px-3 text-xs',
        md: 'h-9 gap-1.5 px-3.5 text-md',
        icon: 'h-7 w-7 font-normal',
        'icon-sm': 'h-7 w-7 font-normal',
        /** Dense spots only (banner retry, chip ×, folder-header actions inside a h-8 bar). */
        'icon-xs': 'h-7 w-7 font-normal',
        'icon-lg': 'h-9 w-9',
        /** A button nested in a 28px bordered chip (cache-expiry, limit-resume): 24px so it fits inside. */
        '2xs': 'h-6 gap-0.5 rounded-md px-1.5 text-2xs font-normal',
        'icon-2xs': 'h-6 w-6 rounded-md font-normal',
      },
    },
    compoundVariants: [
      // The design keeps icon-only ghost buttons muted; only ghost buttons with a label read as --foreground.
      { variant: 'ghost', size: ['icon', 'icon-sm', 'icon-xs', 'icon-lg', 'icon-2xs'], class: 'text-muted-foreground hover:text-foreground' },
    ],
    defaultVariants: { variant: 'primary', size: 'sm' },
  },
)

type ButtonVariants = VariantProps<typeof button>

const props = withDefaults(defineProps<{
  variant?: ButtonVariants['variant']
  size?: ButtonVariants['size']
  type?: 'button' | 'submit' | 'reset'
  disabled?: boolean
}>(), {
  type: 'button',
  disabled: false,
})

// Classes that place the box in its parent (margin, flex / grid item, width). On a wrapped
// Button they move to the wrapper, which takes the button's place; the look stays on the button.
const PLACEMENT = /^(m[trblxyse]?-|flex-(1|auto|initial|none)$|grow|shrink|basis-|self-|justify-self-|place-self-|order-|col-|row-|w-|min-w-|max-w-)/

/** Last segment after the variants (`sm:-ml-2` -> `ml-2`); a `:` inside `[...]` or `(...)` is not a variant. */
function utilityOf(token: string): string {
  let depth = 0
  let start = 0
  for (let i = 0; i < token.length; i++) {
    if (token[i] === '[' || token[i] === '(') depth++
    else if (token[i] === ']' || token[i] === ')') depth = Math.max(0, depth - 1)
    else if (token[i] === ':' && depth === 0) start = i + 1
  }
  return token.slice(start).replace(/^!|!$/g, '').replace(/^-/, '')
}

const attrs = useAttrs()
// Whether the call site binds `disabled` at all, read from the raw vnode props, not from the
// value: Vue turns `:disabled="busy[id]"` that is still undefined into the default `false`.
// A compiled template emits the same prop keys on every render of a call site, so the answer
// never changes for a Button; it is read in render, from the vnode of that render.
const instance = getCurrentInstance()
const bindsDisabled = () => 'disabled' in (instance?.vnode.props ?? {})
const split = computed(() => {
  const own: string[] = []
  const placement: string[] = []
  for (const token of String(attrs.class ?? '').split(/\s+/)) {
    if (token) (PLACEMENT.test(utilityOf(token)) ? placement : own).push(token)
  }
  return { own: own.join(' '), placement: placement.join(' ') }
})
const base = computed(() => ['ui-btn', `ui-btn-${props.variant ?? 'primary'}`, button({ variant: props.variant, size: props.size })])
const classes = computed(() => cn(base.value, attrs.class as string | undefined))
// Inside the wrapper the button stretches to the wrapper's one grid cell (a fixed size stays)
// and may shrink with it (`min-w-0`), so the pair lays out like the bare button did.
const wrappedClasses = computed(() => cn(base.value, split.value.own, 'min-w-0'))
const wrapperClasses = computed(() => cn('inline-grid', split.value.placement))
const wrapperTitle = computed(() => attrs.title as string | undefined)

// The button has no pointer events while disabled, so a click lands on the wrapper. Stop it
// there, as a browser drops a click on a disabled button: a DropdownMenu trigger or a
// clickable row around it must not react.
function stopWhileDisabled(e: MouseEvent) {
  if (props.disabled) e.stopPropagation()
}
</script>

<template>
  <!-- A disabled button gets no pointer events, so its title never shows on hover. A Button
       that binds `disabled` and has a title sits in a span with the same title (hover while
       disabled); the button keeps its own (screen readers, hover while enabled). Keyed on the
       bindings, not their values, so toggling never swaps the element (focus, transitions). -->
  <!-- eslint-disable-next-line vuejs-accessibility/no-static-element-interactions, vuejs-accessibility/click-events-have-key-events -- not an interaction: it only stops the click a disabled button lets through, which no key can send -->
  <span
    v-if="bindsDisabled() && 'title' in attrs"
    :class="wrapperClasses"
    :title="wrapperTitle"
    @click="stopWhileDisabled"
  >
    <button
      v-bind="{ ...attrs, class: undefined }"
      :type="type"
      :disabled="disabled"
      :class="wrappedClasses"
    >
      <slot />
    </button>
  </span>
  <button
    v-else
    v-bind="{ ...attrs, class: undefined }"
    :type="type"
    :disabled="disabled"
    :class="classes"
  >
    <slot />
  </button>
</template>
