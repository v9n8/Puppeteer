<script setup lang="ts">
/**
 * Bottom sheet for this phone's push notifications: turn them on (or learn how
 * to — iOS needs the app on the Home Screen first), see whether they are on,
 * send a test, turn them off. Only shown when the Host advertises `push`.
 */
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Spinner } from '@/components/ui'
import { Share } from 'lucide-vue-next'
import type { PushStore } from '../pushStore'
import type { PushEventsWire } from '../protocol'
import { useSheetFocus } from '../useSheetFocus'

const props = defineProps<{ push: PushStore }>()
const emit = defineEmits<{ close: [] }>()

const { t } = useI18n()

const panel = ref<HTMLElement | null>(null)
useSheetFocus(panel)

const s = computed(() => props.push.state)
const ui = computed(() => props.push.ui())

/** What the desktop sends at all (its switches). */
const kinds = computed(() => {
  // A desktop older than the `stuck` push does not send that switch.
  const e: (PushEventsWire & { stuck?: boolean }) | null = s.value.events
  if (!e) return ''
  return (['pending', 'done', 'failed', 'stuck'] as const)
    .filter((k) => e[k])
    .map((k) => t(`controller.push.kinds.${k}`))
    .join(' · ')
})
</script>

<template>
  <div class="absolute inset-0 z-20 flex flex-col justify-end">
    <!-- The tap target behind the panel: a touch shortcut whose keyboard and
         screen-reader equivalent is Close, so it stays out of the accessibility tree. -->
    <div aria-hidden="true" class="absolute inset-0 bg-black/50" @click="emit('close')" />
    <div
      ref="panel"
      role="dialog"
      aria-modal="true"
      :aria-label="t('controller.push.title')"
      tabindex="-1"
      class="relative rounded-t-2xl border-t border-popover-border bg-card px-4 pt-2.5 pb-[max(1.25rem,env(safe-area-inset-bottom))] shadow-2xl outline-none"
    >
      <div class="mx-auto mb-3 h-1.5 w-10 rounded-full bg-foreground/20" />
      <p class="mb-2 text-sm font-semibold">{{ t('controller.push.title') }}</p>

      <p class="text-sm text-foreground/80">{{ t(`controller.push.state.${ui}`) }}</p>

      <ol
        v-if="ui === 'needs_install'"
        class="mt-2 list-decimal space-y-1 pl-5 text-sm text-foreground/70"
      >
        <li>
          {{ t('controller.push.install.share') }}
          <Share class="inline h-3.5 w-3.5 align-text-bottom" />
        </li>
        <li>{{ t('controller.push.install.add') }}</li>
        <li>{{ t('controller.push.install.open') }}</li>
      </ol>

      <p v-if="ui === 'on' && kinds" class="mt-1 text-2xs text-muted-foreground">
        {{ t('controller.push.sends', { kinds }) }}
      </p>
      <p v-if="ui === 'on' || ui === 'off'" class="mt-1 text-2xs text-muted-foreground">
        {{ t('controller.push.privacy') }}
      </p>

      <p v-if="s.error" class="mt-2 text-xs text-destructive">{{ t(`controller.push.errors.${s.error}`) }}</p>
      <p
        v-else-if="s.test"
        class="mt-2 text-xs"
        :class="s.test === 'sent' ? 'text-success' : 'text-destructive'"
      >
        {{ t(`controller.push.test.${s.test}`) }}
      </p>

      <div class="mt-4 grid gap-2" :class="ui === 'on' ? 'grid-cols-2' : 'grid-cols-1'">
        <template v-if="ui === 'off'">
          <Button size="md" :disabled="s.busy || !s.vapidKey" @click="push.enable()">
            <Spinner v-if="s.busy" size="md" />
            {{ t('controller.push.enable') }}
          </Button>
        </template>
        <template v-else-if="ui === 'on'">
          <Button size="md" variant="outline" :disabled="s.busy" @click="push.sendTest()">
            <Spinner v-if="s.busy" size="md" />
            {{ t('controller.push.sendTest') }}
          </Button>
          <Button size="md" variant="outline" :disabled="s.busy" @click="push.disable()">
            {{ t('controller.push.disable') }}
          </Button>
        </template>
        <Button size="md" variant="ghost" class="col-span-full" @click="emit('close')">{{ t('controller.push.close') }}</Button>
      </div>
    </div>
  </div>
</template>
