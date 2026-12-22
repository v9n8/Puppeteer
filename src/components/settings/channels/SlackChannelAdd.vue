<script setup lang="ts">
// Settings → Channels › Add channel › Slack: a Slack source is an MCP server whose
// env holds SLACK_MCP_XOXP_TOKEN, so adding one happens in Settings › MCP.
import { useI18n } from 'vue-i18n'
import { Plus } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import type { SettingsPlace } from '@/lib/settingsSections'

const emit = defineEmits<{ 'open-place': [place: SettingsPlace] }>()

const { t } = useI18n()
</script>

<template>
  <div class="space-y-3 text-xs">
    <p>{{ t('channels.slack.addHelp') }}</p>
    <div class="flex justify-end">
      <Button size="xs" @click="emit('open-place', { section: 'mcp', mcpNew: true })">
        <Plus class="h-3 w-3" />
        {{ t('channels.slack.addMcp') }}
      </Button>
    </div>
  </div>
</template>
