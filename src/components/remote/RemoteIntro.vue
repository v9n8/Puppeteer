<script setup lang="ts">
// Remote control, not set up yet: what it does (this computer ↔ relay ↔ phone), what the
// user needs, and one button to start the setup.
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { ArrowLeftRight, ExternalLink, Lock, Monitor, Server, Smartphone } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { logIgnored } from '@/lib/globalErrors'

const emit = defineEmits<{ start: [] }>()

// The one-command relay install (docker/install.sh) and how to use it.
const RELAY_DOCS_URL = 'https://github.com/v9n8/Puppeteer/blob/main/docs/user/remote-relay.md'

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()

const blocks = [
  { icon: Monitor, name: 'remote.intro.diagram.computer', line: 'remote.intro.diagram.computerLine' },
  { icon: Server, name: 'remote.intro.diagram.relay', line: 'remote.intro.diagram.relayLine' },
  { icon: Smartphone, name: 'remote.intro.diagram.phone', line: 'remote.intro.diagram.phoneLine' },
]

function openRelayDocs() {
  openUrl(RELAY_DOCS_URL).catch((err) => {
    logIgnored('remote.relayDocs', err)
    toastError(err, { summary: t('common.openLinkFailed') })
  })
}
</script>

<template>
  <div class="space-y-6">
    <div class="space-y-1.5">
      <h2 class="text-lg font-semibold text-foreground">{{ t('remote.intro.title') }}</h2>
      <p class="text-sm text-muted-foreground">{{ t('remote.intro.lead') }}</p>
    </div>

    <figure class="space-y-3 rounded-card border border-border/60 bg-muted/20 p-4">
      <div class="flex flex-col items-stretch gap-2 sm:flex-row sm:items-start">
        <template v-for="(b, i) in blocks" :key="b.name">
          <ArrowLeftRight
            v-if="i > 0"
            aria-hidden="true"
            class="h-4 w-4 shrink-0 self-center text-muted-foreground sm:mt-4 sm:self-start"
          />
          <div class="flex flex-1 flex-col items-center gap-1 rounded-lg border border-border/60 bg-card p-3 text-center">
            <component :is="b.icon" aria-hidden="true" class="h-5 w-5 text-primary" />
            <p class="text-sm font-medium text-foreground">{{ t(b.name) }}</p>
            <p class="text-2xs text-muted-foreground">{{ t(b.line) }}</p>
          </div>
        </template>
      </div>
      <p class="flex items-center justify-center gap-1.5 text-2xs text-muted-foreground">
        <Lock aria-hidden="true" class="h-3.5 w-3.5 shrink-0" />
        {{ t('remote.intro.diagram.encrypted') }}
      </p>
      <figcaption class="sr-only">{{ t('remote.intro.diagram.summary') }}</figcaption>
    </figure>

    <div class="space-y-2">
      <h3 class="text-sm font-semibold text-foreground">{{ t('remote.intro.prepare.title') }}</h3>
      <ol class="list-decimal space-y-1.5 pl-5 text-sm text-foreground">
        <li>
          {{ t('remote.intro.prepare.relay') }}
          <button
            type="button"
            class="ml-1 inline-flex cursor-pointer items-center gap-1 text-xs text-primary hover:underline"
            @click="openRelayDocs"
          >
            {{ t('remote.intro.prepare.relayLink') }}
            <ExternalLink aria-hidden="true" class="h-3 w-3" />
          </button>
        </li>
        <li>{{ t('remote.intro.prepare.phone') }}</li>
      </ol>
    </div>

    <Button size="md" @click="emit('start')">{{ t('remote.intro.start') }}</Button>
  </div>
</template>
