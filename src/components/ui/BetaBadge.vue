<script setup lang="ts">
// "Beta" mark on a screen, a sidebar row or a Settings section that is not
// finished yet. The tip opens at once on hover and, standalone, on keyboard
// focus (InfoTip), which `title` cannot do.
// Inside a link or button (sidebar, Settings nav) the badge must not be a focus
// stop of its own: the parent passes `descId`, gets the tip as a hidden node with
// that id and points its `aria-describedby` at it, so Tab on the row reads it.
import { useI18n } from 'vue-i18n'
import Badge from './Badge.vue'
import InfoTip from './InfoTip.vue'

defineProps<{
  /** Tooltip text; defaults to the shared "experimental" notice. */
  tip?: string
  /** Set when the badge sits inside a link / button: id of the description node for that parent. */
  descId?: string
}>()

const { t } = useI18n()
</script>

<template>
  <span class="inline-flex shrink-0">
    <InfoTip :text="tip ?? t('common.beta.tip')">
      <template #trigger="{ describedby }">
        <Badge
          v-if="descId"
          tone="warning"
          size="xs"
        >{{ t('common.beta.badge') }}</Badge>
        <Badge
          v-else
          tone="warning"
          size="xs"
          tabindex="0"
          role="img"
          :aria-label="t('common.beta.badge')"
          :aria-describedby="describedby"
          class="cursor-help focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >{{ t('common.beta.badge') }}</Badge>
      </template>
    </InfoTip>
    <!-- InfoTip's own description id is private to it; the parent needs one it knows. -->
    <span v-if="descId" :id="descId" class="sr-only" aria-hidden="true">{{ tip ?? t('common.beta.tip') }}</span>
  </span>
</template>
