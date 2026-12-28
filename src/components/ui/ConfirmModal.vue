<script setup lang="ts">
// Global confirm-dialog host. Mount once (in App.vue); triggered from anywhere
// via useConfirm().confirm(). Replaces the browser-native confirm() so dialogs
// match the app's design system (dark theme, indigo primitives).
import { nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Modal, Button, Badge } from '@/components/ui'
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
  <Modal :open="state.open" :title="state.title || t('common.confirm')" :size="state.details.length ? 'md' : 'sm'" @close="respond(null)">
    <div class="flex gap-3 px-4 py-4">
      <div
        class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
        :class="state.variant === 'destructive' ? 'bg-destructive/10 text-destructive' : 'bg-primary/10 text-primary'"
      >
        <AlertTriangle class="h-4 w-4" />
      </div>
      <p class="text-sm text-muted-foreground whitespace-pre-line self-center min-w-0 [overflow-wrap:anywhere]">{{ state.message }}</p>
    </div>
    <!-- Focusable so a keyboard user can scroll a long list. -->
    <div
      v-if="state.details.length"
      role="region"
      :aria-label="state.title || t('common.confirm')"
      tabindex="0"
      class="mx-4 mb-4 max-h-72 overflow-y-auto rounded-md border border-border px-3 py-2"
    >
      <section v-for="(group, g) in state.details" :key="g" :class="g > 0 ? 'mt-3 border-t border-border pt-3' : ''">
        <h3 class="text-xs font-medium text-foreground [overflow-wrap:anywhere]">{{ group.title }}</h3>
        <div v-for="(section, s) in group.sections" :key="s" class="mt-2">
          <p class="text-xs text-foreground">
            <span class="font-mono">{{ section.label }}</span>
            <span v-if="section.hint" class="text-muted-foreground"> · {{ section.hint }}</span>
          </p>
          <ul v-if="section.items.length" class="mt-1 space-y-1 pl-3">
            <li v-for="(item, i) in section.items" :key="i" class="flex items-start gap-2">
              <span class="min-w-0 font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">{{ item.text }}</span>
              <Badge v-if="item.warn" tone="warning">{{ item.warn }}</Badge>
            </li>
          </ul>
          <p v-if="section.more" class="mt-1 pl-3 text-xs text-muted-foreground">{{ section.more }}</p>
        </div>
      </section>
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
