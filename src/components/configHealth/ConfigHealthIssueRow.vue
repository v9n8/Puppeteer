<script setup lang="ts">
// One config health issue on the /health page: severity icon, what is wrong,
// what it breaks, and the actions the backend allows (fix, open the setting,
// dismiss a warning / info).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, Info, XCircle } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { backendErrorText } from '@/lib/backendError'
import { canDismiss, issueKeys, type HealthIssue } from '@/lib/configHealth'

const props = defineProps<{ issue: HealthIssue; busy: boolean }>()
const emit = defineEmits<{ fix: []; open: []; dismiss: [] }>()

const { t, te } = useI18n()

const text = computed(() => issueKeys(props.issue, (key) => te(key), (error) => backendErrorText(error, t)))
const icon = computed(() => ({ error: XCircle, warn: AlertTriangle, info: Info })[props.issue.severity])
const iconClass = computed(() => ({ error: 'text-destructive', warn: 'text-warning', info: 'text-muted-foreground' })[props.issue.severity])
</script>

<template>
  <li class="flex flex-wrap items-start gap-x-3 gap-y-1.5 px-3 py-2.5">
    <component :is="icon" class="mt-0.5 h-4 w-4 shrink-0" :class="iconClass" :aria-label="t(`configHealth.severity.${issue.severity}`)" />
    <div class="min-w-0 flex-1 basis-64">
      <p class="break-words text-sm font-medium">{{ t(text.title.key, text.title.params) }}</p>
      <p class="mt-0.5 break-words text-xs text-muted-foreground">{{ t(text.impact.key, text.impact.params) }}</p>
    </div>
    <div class="flex shrink-0 flex-wrap items-center gap-1">
      <Button v-if="issue.fix" variant="outline" size="xs" :disabled="busy" @click="emit('fix')">{{ t(issue.fix.label_key) }}</Button>
      <Button v-if="issue.open_target" variant="ghost" size="xs" @click="emit('open')">
        {{ t('configHealth.action.openSetting') }}
      </Button>
      <Button
        v-if="canDismiss(issue)"
        variant="ghost"
        size="xs"
        :disabled="busy"
        :title="t('configHealth.action.dismissTitle')"
        @click="emit('dismiss')"
      >{{ t('configHealth.action.dismiss') }}</Button>
    </div>
  </li>
</template>
