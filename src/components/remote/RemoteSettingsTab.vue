<script setup lang="ts">
// Settings tab: the technical parts under plain headings, each saving on its own. No
// primary button here: the main job of the screen stays on Overview.
import { useI18n } from 'vue-i18n'
import { Card, SectionLabel } from '@/components/ui'
import RemoteConnectionSettings from './RemoteConnectionSettings.vue'
import RemoteSecuritySettings from './RemoteSecuritySettings.vue'
import RemotePushSettings from './RemotePushSettings.vue'
import RemoteKeepAwakeRow from './RemoteKeepAwakeRow.vue'
import RemoteDangerZone from './RemoteDangerZone.vue'

const { t } = useI18n()
</script>

<template>
  <div class="space-y-6">
    <section class="space-y-2">
      <SectionLabel as="h2">{{ t('remote.settingsTab.groups.connection') }}</SectionLabel>
      <Card body-class="p-4 space-y-4"><RemoteConnectionSettings /></Card>
    </section>
    <section class="space-y-2">
      <SectionLabel as="h2">{{ t('remote.settingsTab.groups.security') }}</SectionLabel>
      <Card body-class="p-4 space-y-4"><RemoteSecuritySettings /></Card>
    </section>
    <section class="space-y-2">
      <SectionLabel as="h2">{{ t('remote.settingsTab.groups.notifications') }}</SectionLabel>
      <RemotePushSettings />
    </section>
    <section class="space-y-2">
      <SectionLabel as="h2">{{ t('remote.settingsTab.groups.computer') }}</SectionLabel>
      <Card body-class="p-4"><RemoteKeepAwakeRow /></Card>
    </section>
    <!-- Last on the page, so nothing destructive sits between the everyday settings. -->
    <RemoteDangerZone />
  </div>
</template>
