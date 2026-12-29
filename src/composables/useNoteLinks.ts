// A click in a note's rendered markdown (items/ItemBody, secretNotes/SecretNoteDetail,
// notes/MarkdownField): a link opens outside the webview — a URL in the OS browser,
// a file (relative to the note's project unless absolute) in the app's file viewer
// window (lib/noteLinks decides which).
import { useI18n } from 'vue-i18n'
import { openFileWindow } from '@/lib/fileWindow'
import { noteLinkTarget, resolveNotePath } from '@/lib/noteLinks'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { useToast } from '@/composables/useToast'
import { useProjectsStore } from '@/stores/projects'

export function useNoteLinks(projectId: () => string | null) {
  const { t } = useI18n()
  const { toast } = useToast()
  const { openLink: openExternalLink } = useOpenExternal()
  const projects = useProjectsStore()

  const projectPath = () => projects.projects.find((p) => p.id === projectId())?.path ?? null

  async function openFile(path: string) {
    let root = projectPath()
    if (!root) {
      await projects.fetchProjects()
      root = projectPath()
    }
    if (!root) {
      toast.error(t('item.noProjectPath'))
      return
    }
    const abs = resolveNotePath(path, root)
    try {
      await openFileWindow(root, abs)
    } catch (err) {
      toast.error(t('item.openFileFailed', { path: abs, error: String(err) }))
    }
  }

  /** Open the link the click hit; true when it hit one (the webview never follows it). */
  function openLink(e: MouseEvent): boolean {
    const anchor = (e.target as HTMLElement | null)?.closest('a')
    if (!anchor) return false
    e.preventDefault()
    const target = noteLinkTarget(anchor.getAttribute('href') ?? '')
    if (target?.kind === 'url') {
      openExternalLink(target.url, 'note.openLink')
    } else if (target) {
      void openFile(target.path)
    }
    return true
  }

  return { openLink }
}
