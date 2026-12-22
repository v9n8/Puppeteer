<script setup lang="ts">
// One worktree script being edited: program + arguments (argv, no shell) or, with
// "Run through shell", one command line; timeout, ignore errors, order, and the exact
// command it will run on this machine. The backend checks it again on Save.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowDown, ArrowUp, Trash2 } from 'lucide-vue-next'
import { Button, Checkbox, Input, Textarea, ToggleSwitch } from '@/components/ui'
import { commandPreview, shellCharIn, type ScriptDraft, type ShellView } from '@/lib/worktreeScripts'

const props = defineProps<{
  modelValue: ScriptDraft
  shell: ShellView
  index: number
  count: number
  maxTimeout: number
}>()
const emit = defineEmits<{
  'update:modelValue': [value: ScriptDraft]
  move: [to: number]
  remove: []
}>()

const { t } = useI18n()

function patch(p: Partial<ScriptDraft>) {
  emit('update:modelValue', { ...props.modelValue, ...p })
}

const preview = computed(() => commandPreview(props.modelValue, props.shell))
const shellChar = computed(() => {
  const d = props.modelValue
  if (d.use_shell) return null
  return shellCharIn(d.program.trim()) ?? shellCharIn(d.argsText.replace(/\r?\n/g, ''))
})
</script>

<template>
  <div class="space-y-2 px-4 py-3">
    <div class="flex items-center gap-2">
      <span class="w-5 shrink-0 text-2xs tabular-nums text-muted-foreground">{{ index + 1 }}.</span>
      <ToggleSwitch
        :checked="modelValue.use_shell"
        :label="t('projectDetail.worktreeScripts.useShell')"
        @toggle="patch({ use_shell: !modelValue.use_shell })"
      />
      <span class="text-xs" :title="t('projectDetail.worktreeScripts.useShellHint')">{{ t('projectDetail.worktreeScripts.useShell') }}</span>
      <span class="ml-auto flex shrink-0 items-center">
        <Button
          variant="ghost"
          size="icon-sm"
          :disabled="index === 0"
          :title="t('projectDetail.worktreeScripts.moveUp')"
          :aria-label="t('projectDetail.worktreeScripts.moveUp')"
          @click="emit('move', index - 1)"
        >
          <ArrowUp class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          :disabled="index === count - 1"
          :title="t('projectDetail.worktreeScripts.moveDown')"
          :aria-label="t('projectDetail.worktreeScripts.moveDown')"
          @click="emit('move', index + 1)"
        >
          <ArrowDown class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          :title="t('projectDetail.worktreeScripts.remove')"
          :aria-label="t('projectDetail.worktreeScripts.remove')"
          @click="emit('remove')"
        >
          <Trash2 class="h-3.5 w-3.5" />
        </Button>
      </span>
    </div>

    <label class="block space-y-1 pl-7">
      <span class="text-2xs text-muted-foreground">
        {{ modelValue.use_shell ? t('projectDetail.worktreeScripts.line') : t('projectDetail.worktreeScripts.program') }}
      </span>
      <Input
        :model-value="modelValue.program"
        class="w-full font-mono"
        :placeholder="modelValue.use_shell ? t('projectDetail.worktreeScripts.linePlaceholder') : t('projectDetail.worktreeScripts.programPlaceholder')"
        spellcheck="false"
        @update:model-value="patch({ program: $event })"
      />
    </label>

    <label v-if="!modelValue.use_shell" class="block space-y-1 pl-7">
      <span class="text-2xs text-muted-foreground">{{ t('projectDetail.worktreeScripts.args') }}</span>
      <Textarea
        :model-value="modelValue.argsText"
        rows="2"
        class="w-full font-mono"
        spellcheck="false"
        @update:model-value="patch({ argsText: $event })"
      />
      <span class="block text-2xs text-muted-foreground">{{ t('projectDetail.worktreeScripts.argsHint') }}</span>
    </label>

    <div class="flex flex-wrap items-center gap-4 pl-7">
      <label class="flex items-center gap-2 text-xs">
        {{ t('projectDetail.worktreeScripts.timeout') }}
        <Input
          type="number"
          min="1"
          :max="maxTimeout"
          class="w-20"
          :model-value="modelValue.timeout_s"
          @update:model-value="patch({ timeout_s: Number($event) })"
        />
      </label>
      <Checkbox
        :model-value="modelValue.ignore_error"
        :label="t('projectDetail.worktreeScripts.ignoreError')"
        @update:model-value="patch({ ignore_error: $event })"
      />
    </div>

    <p v-if="shellChar" class="pl-7 text-2xs text-warning">{{ t('projectDetail.worktreeScripts.shellChar', { char: shellChar }) }}</p>
    <p v-if="modelValue.program.trim()" class="truncate pl-7 font-mono text-2xs text-muted-foreground" :title="preview">
      {{ t('projectDetail.worktreeScripts.willRun') }} {{ preview }}
    </p>
  </div>
</template>
