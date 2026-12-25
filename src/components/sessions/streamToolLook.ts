// How a tool card of the run log looks and what its running status says
// (components/StreamLog.vue and its tool cards here). The lucide icons and `t`
// keep this out of lib/streamLogTools, which runs under `node --test`.
import type { Component } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  Wrench, Terminal, FilePen, FilePlus2, FileText, Search, Globe, ListTodo, Bot, MessageCircleQuestion, ClipboardList, Server,
} from 'lucide-vue-next'
import type { StreamEntry } from '@/lib/streamEvents'
import { toolStyle as toolLook, type ToolIconName } from '@/lib/toolStyle'
import { formatActivityDuration } from '@/lib/turnActivity'

// lib/toolStyle names each tool's icon; map the name to its lucide component.
const TOOL_ICONS: Record<ToolIconName, Component> = {
  Server, Terminal, FilePen, FilePlus2, FileText, Search, Globe, ListTodo, Bot, MessageCircleQuestion, ClipboardList, Wrench,
}
export function toolStyle(name: string) {
  const s = toolLook(name)
  return { ...s, icon: TOOL_ICONS[s.iconName] }
}

// `tool_progress` counts whole seconds; `12.0s` would read as false precision.
function formatElapsed(secs: number): string {
  return secs < 60 ? `${secs}s` : formatActivityDuration(secs * 1000)
}

/** `runningText(e, idle)`: a running tool card's status, how long it has run once the engine says. */
export function useRunningText() {
  const { t } = useI18n()
  return (e: StreamEntry, idle: string): string =>
    e.kind === 'tool' && e.elapsedSecs ? t('streamLog.runningFor', { time: formatElapsed(e.elapsedSecs) }) : idle
}
