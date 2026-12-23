<script setup lang="ts">
// Global confirm-dialog host. Mount once (in App.vue); triggered from anywhere
// via useConfirm().confirm(). Replaces the browser-native confirm() so dialogs
// match the app's design system (dark theme, indigo primitives).
import { nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Modal, Button } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { AlertTriangle } from 'lucide-vue-next'

const { t } = useI18n()
const { state, respond } = useConfirm()

// A notice has one button: focus it so Enter closes the dialog. A caller that
// asks for `focusCancel` gets Cancel focused, so Enter keeps the safe choice;
// one that asks for `focusConfirm` gets the confirm button, so Enter confirms.
const confirmBtn = ref<{ $el?: HTMLElement } | null>(null)
const cancelBtn = ref<{ $el?: HTMLElement } | null>(null)
watch(
  () => state.open && (state.single || state.focusCancel || state.focusConfirm),
  async (focusIt) => {
    if (!focusIt) return
    await nextTick()
    ;(state.focusCancel && !state.single ? cancelBtn : confirmBtn).value?.$el?.focus()
  },
)
</script>

<template>
  <Modal :open="state.open" :title="state.title || t('common.confirm')" size="sm" @close="respond(null)">
    <div class="flex gap-3 px-4 py-4">
      <div
        class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
        :class="state.variant === 'destructive' ? 'bg-destructive/10 text-destructive' : 'bg-primary/10 text-primary'"
      >
        <AlertTriangle class="h-4 w-4" />
      </div>
      <p class="text-sm text-muted-foreground whitespace-pre-line self-center min-w-0 [overflow-wrap:anywhere]">{{ state.message }}</p>
    </div>
    <template #footer>
      <!-- Wraps when a second action and a long label don't fit on one line. -->
      <div class="flex w-full flex-wrap justify-end gap-2">
        <Button v-if="!state.single" ref="cancelBtn" variant="outline" @click="respond(null)">{{ state.cancelLabel || t('common.cancel') }}</Button>
        <Button v-if="state.altLabel" variant="outline" @click="respond('alt')">{{ state.altLabel }}</Button>
        <Button ref="confirmBtn" :variant="state.variant === 'destructive' ? 'destructive' : 'primary'" @click="respond('confirm')">
          {{ state.confirmLabel || t('common.confirm') }}
        </Button>
      </div>
    </template>
  </Modal>
</template>
