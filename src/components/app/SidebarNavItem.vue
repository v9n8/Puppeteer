<script setup lang="ts">
// One sidebar row: a link to a screen, or (when `action` is set) a button that
// opens a window instead of navigating. 32px high, 14px label, 16px icon; the
// current one gets the accent fill and the 2px primary bar on the left.
// `compact` is the icon rail's version: a 36px icon button, the label (and the
// badge's number) in the tooltip, ↗ on the icon's corner; no badge pill.
// `beta` (unfinished screen): the full row shows the Beta badge after the name, the
// rail a dot on the icon's lower corner and "Beta" in the tooltip.
import { computed, useId, type Component } from 'vue'
import { RouterLink } from 'vue-router'
import { useI18n } from 'vue-i18n'
import { ArrowUpRight } from 'lucide-vue-next'
import { BetaBadge } from '@/components/ui'
import SidebarBadge, { type NavBadge } from './SidebarBadge.vue'

const props = defineProps<{
  label: string
  icon: Component
  /** Route to go to (unused for a window button). */
  to?: string
  /** Opens a window; makes the row a button. */
  action?: () => unknown
  active?: boolean
  /** The screen's saved open mode is its own window: shows ↗. */
  inOwnWindow?: boolean
  badge?: NavBadge | null
  /** Icon rail: icon only. */
  compact?: boolean
  /** Compact only: what the badge's number means, appended to the tooltip. */
  badgeTip?: string
  /** Unfinished screen: Beta badge (full row) or dot (rail). */
  beta?: boolean
}>()

const { t } = useI18n()
// The row is the control, so the badge only describes it (BetaBadge `descId`).
const betaDescId = useId()
const describedBy = computed(() => (props.beta && !props.compact ? betaDescId : undefined))

const ROW =
  'relative flex h-8 w-full items-center gap-2.5 rounded-sm px-2 text-md transition-colors cursor-pointer select-none ' +
  'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring'
const IDLE = 'text-muted-foreground hover:text-foreground hover:bg-accent'
const RAIL =
  'relative flex h-9 w-full items-center justify-center gap-2.5 rounded-sm text-md transition-colors cursor-pointer select-none ' +
  'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring'
const CURRENT = 'is-active bg-accent text-foreground font-medium'

const base = computed(() => (props.compact ? RAIL : ROW))
// A window button says so in its tooltip; in the rail the badge's meaning too.
const tip = computed(() => {
  const parts = [props.label]
  if (props.compact && props.badgeTip) parts.push(props.badgeTip)
  if (props.compact && props.beta) parts.push(t('common.beta.badge'))
  return parts.join(' · ')
})
</script>

<template>
  <button
    v-if="action"
    type="button"
    :class="[base, active ? CURRENT : IDLE]"
    :title="inOwnWindow ? `${tip} — ${t('nav.opensInWindow')}` : tip"
    :aria-label="compact ? tip : undefined"
    :aria-describedby="describedBy"
    @click="action()"
  >
    <component :is="icon" class="h-4 w-4 shrink-0" />
    <template v-if="!compact">
      <span class="flex min-w-0 flex-1 items-center gap-1.5">
        <span class="truncate text-left">{{ label }}</span>
        <BetaBadge v-if="beta" :desc-id="betaDescId" />
      </span>
      <span v-if="inOwnWindow" class="shrink-0" :title="t('nav.openInWindow')" :aria-label="t('nav.openInWindow')">
        <ArrowUpRight class="h-4 w-4" />
      </span>
      <SidebarBadge :badge="badge" />
    </template>
    <ArrowUpRight v-else-if="inOwnWindow" class="absolute right-px top-px h-3 w-3" />
    <span v-if="inOwnWindow" class="sr-only">({{ t('nav.opensInWindow') }})</span>
    <span v-if="beta && compact" class="absolute bottom-1 right-1 h-1.5 w-1.5 rounded-full bg-warning" aria-hidden="true" />
  </button>
  <RouterLink
    v-else
    :to="to ?? '/'"
    :class="[base, active ? CURRENT : IDLE]"
    :title="compact ? tip : undefined"
    :aria-label="compact ? tip : undefined"
    :aria-describedby="describedBy"
  >
    <span
      v-if="active"
      class="app-nav-indicator absolute left-0 inset-y-[6px] w-[2px] rounded-r-full bg-primary"
    />
    <component :is="icon" class="h-4 w-4 shrink-0" />
    <template v-if="!compact">
      <span class="flex min-w-0 flex-1 items-center gap-1.5">
        <span class="truncate">{{ label }}</span>
        <BetaBadge v-if="beta" :desc-id="betaDescId" />
      </span>
      <span v-if="inOwnWindow" class="shrink-0" :title="t('nav.openInWindow')" :aria-label="t('nav.openInWindow')">
        <ArrowUpRight class="h-4 w-4" />
      </span>
      <SidebarBadge :badge="badge" />
    </template>
    <ArrowUpRight v-else-if="inOwnWindow" class="absolute right-px top-px h-3 w-3" />
    <span v-if="beta && compact" class="absolute bottom-1 right-1 h-1.5 w-1.5 rounded-full bg-warning" aria-hidden="true" />
  </RouterLink>
</template>
