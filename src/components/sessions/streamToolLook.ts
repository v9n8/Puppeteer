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
import { formatRunningDuration, toolRunningSecs } from '@/lib/runningDuration'

// lib/toolStyle names each tool's icon; map the name to its lucide component.
const TOOL_ICONS: Record<ToolIconName, Component> = {
  Server, Terminal, FilePen, FilePlus2, FileText, Search, Globe, ListTodo, Bot, MessageCircleQuestion, ClipboardList, Wrench,
}
export function toolStyle(name: string) {
  const s = toolLook(name)
  return { ...s, icon: TOOL_ICONS[s.iconName] }
}

/**
 * `runningText(e, idle, live, now)`: a running tool card's status — how long it
 * has run, from its start mark while the run is live (the card's own clock
 * gives `now`), else once the engine says; the idle word until then.
 */
export function useRunningText() {
  const { t } = useI18n()
  return (e: StreamEntry, idle: string, live: boolean, now: number): string => {
    const secs = e.kind === 'tool' ? toolRunningSecs(e, live, now) : undefined
    return secs === undefined ? idle : t('streamLog.runningFor', { time: formatRunningDuration(secs * 1000) })
  }
}
