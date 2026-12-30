<script setup lang="ts">
// Notices above the secret notes list (components/secretNotes/SecretNotesPane): notes
// of another vault (a backup import, another device) to merge with that vault's
// password, and notes whose vault has not reached this device yet.
import { useI18n } from 'vue-i18n'
import { AlertCircle } from 'lucide-vue-next'
import { Banner, Button, Input, Spinner } from '@/components/ui'

defineProps<{
  /** Notes of an older vault, mergeable with its password. */
  legacyCount: number
  /** Notes whose vault has not reached this device yet. */
  pendingCount: number
  merging: boolean
}>()

const mergePassword = defineModel<string>('mergePassword', { required: true })

const emit = defineEmits<{ merge: [] }>()

const { t } = useI18n()
</script>

<template>
  <form v-if="legacyCount" class="mb-2" @submit.prevent="emit('merge')">
    <Banner tone="warning" :icon="AlertCircle">
      <p>{{ t('secretNotes.merge.help', { n: legacyCount }) }}</p>
      <div class="mt-1.5 flex items-center gap-1.5">
        <Input
          v-model="mergePassword"
          type="password"
          autocomplete="off"
          size="xs"
          :placeholder="t('secretNotes.merge.password')"
          :aria-label="t('secretNotes.merge.password')"
        />
        <Button type="submit" size="xs" class="shrink-0" :disabled="merging || !mergePassword">
          <Spinner v-if="merging" size="xs" />
          {{ t('secretNotes.merge.button') }}
        </Button>
      </div>
    </Banner>
  </form>
  <p v-if="pendingCount" class="mb-2 px-1.5 text-2xs text-muted-foreground">
    {{ t('secretNotes.pending', { n: pendingCount }) }}
  </p>
</template>
