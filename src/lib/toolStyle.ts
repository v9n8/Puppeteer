/**
 * The look of a tool row in the chat (components/StreamLog.vue and the steps
 * inside an Agent card). The icon shape tells tool kinds apart; the colour is
 * one neutral tone for every tool, because colour is kept for state (running,
 * done, error) and a per-tool palette made rows read as warnings or errors
 * (Write was rose, Edit amber). The icon is named, not imported, so this file
 * runs under `node --test` without lucide.
 */

export type ToolIconName =
  | 'Server' | 'Terminal' | 'FilePen' | 'FilePlus2' | 'FileText' | 'Search'
  | 'Globe' | 'ListTodo' | 'Bot' | 'MessageCircleQuestion' | 'ClipboardList' | 'Wrench'

export interface ToolStyle {
  iconName: ToolIconName
  iconClass: string
  nameClass: string
  /** Left border of the row. */
  barClass: string
}

const NEUTRAL = {
  iconClass: 'text-muted-foreground',
  nameClass: 'text-foreground/80',
  barClass: 'border-l-foreground/20',
}

function toolIconName(name: string): ToolIconName {
  const n = (name || '').toLowerCase()
  if (n === 'mcp' || n.startsWith('mcp__')) return 'Server'
  if (n === 'bash' || n === 'bashoutput' || n === 'killshell' || n === 'killbash') return 'Terminal'
  if (n === 'edit' || n === 'multiedit' || n === 'notebookedit') return 'FilePen'
  if (n === 'write') return 'FilePlus2'
  if (n === 'read') return 'FileText'
  if (n === 'grep' || n === 'glob' || n === 'toolsearch') return 'Search'
  if (n === 'webfetch' || n === 'websearch') return 'Globe'
  if (n === 'todowrite') return 'ListTodo'
  if (n === 'task' || n === 'agent') return 'Bot'
  if (n === 'askuserquestion') return 'MessageCircleQuestion'
  if (n === 'exitplanmode') return 'ClipboardList'
  return 'Wrench'
}

export function toolStyle(name: string): ToolStyle {
  return { iconName: toolIconName(name), ...NEUTRAL }
}
