// One icon per permission mode, shared by the picker's button and its
// permission bar; plan and bypass keep the icons the old mode chip used.
import type { Component } from 'vue'
import { Hand, ListChecks, Pencil, ShieldAlert, ShieldQuestion, WandSparkles } from 'lucide-vue-next'
import type { PermissionTone } from '@/lib/modelPicker'

const MODE_ICONS: Record<string, Component> = {
  auto: WandSparkles,
  default: Hand,
  acceptEdits: Pencil,
  plan: ListChecks,
  bypassPermissions: ShieldAlert,
}

export function modeIcon(mode: string): Component {
  return MODE_ICONS[mode] ?? ShieldQuestion
}

/** Theme colour of a permissionTone (no colour for the safe modes). */
export function toneClass(tone: PermissionTone): string {
  return tone === 'danger' ? 'text-destructive' : tone === 'warning' ? 'text-warning' : ''
}
