<script setup lang="ts">
// The composer toolbar's MCP button: this Session's MCP servers (RunMcpSection)
// in a popover teleported to <body> like the model picker's, since a narrow
// Session column would clip it. It closes on Esc, an outside press or another
// Session on screen.
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Plug } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { moveFocusOut } from '@/lib/modelPicker'
import RunMcpSection from './RunMcpSection.vue'
import { clickLeavesRunSettings, useRunSettingsPanel } from './useRunSettingsPanel'

const props = defineProps<{ runId: string; running: boolean }>()

const { t } = useI18n()

const isOpen = ref(false)
const root = ref<HTMLElement | null>(null)
const { panel, pos } = useRunSettingsPanel(root)

function toggle() {
  isOpen.value = !isOpen.value
}

// The leaving panel would hold focus until it is removed: back to the button first.
function onEsc(e: KeyboardEvent) {
  if (!isOpen.value) return
  e.stopPropagation()
  moveFocusOut(panel.value, () => root.value?.querySelector('button'))
  isOpen.value = false
}

function onPointerDown(e: MouseEvent) {
  if (isOpen.value && clickLeavesRunSettings(e.target, root.value)) isOpen.value = false
}
onMounted(() => document.addEventListener('mousedown', onPointerDown))
onBeforeUnmount(() => document.removeEventListener('mousedown', onPointerDown))

watch(() => props.runId, () => { isOpen.value = false })
</script>

<template>
  <div ref="root" class="relative inline-flex shrink-0">
    <!-- Bordered like the model picker and style chips beside it. -->
    <Button
      variant="outline"
      size="icon"
      class="shrink-0"
      :title="t('run.mcpButton')"
      :aria-label="t('run.mcpButton')"
      aria-haspopup="dialog"
      :aria-expanded="isOpen"
      @click="toggle"
      @keydown.esc="onEsc"
    >
      <Plug class="h-3.5 w-3.5" />
    </Button>
    <Teleport to="body">
      <transition
        enter-active-class="transition duration-150 ease-out"
        enter-from-class="opacity-0 translate-y-1"
        leave-active-class="transition duration-100 ease-in"
        leave-to-class="opacity-0 translate-y-1"
      >
        <div
          v-if="isOpen"
          ref="panel"
          data-run-settings-panel
          role="dialog"
          class="fixed z-50 w-72 max-w-[calc(100vw-2rem)] max-h-[calc(100vh-1rem)] overflow-y-auto rounded-md border border-popover-border bg-popover p-3 shadow-lg shadow-black/20"
          :style="{ left: `${pos.left}px`, top: `${pos.top}px` }"
          :aria-label="t('run.mcpSetting')"
          @keydown.esc="onEsc"
        >
          <RunMcpSection :run-id="runId" :running="running" />
        </div>
      </transition>
    </Teleport>
  </div>
</template>
