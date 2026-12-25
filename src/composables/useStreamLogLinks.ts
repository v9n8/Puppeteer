// File links in the run log (components/StreamLog.vue and its tool cards in
// components/sessions): inline code and bare paths in rendered text that name a
// real file, a click or Enter on one, the right-click file menu, and the file
// tokens of a sent prompt. Each log or card calls it once: the state is its own.
import { ref } from 'vue'
import { codePathCandidate, findPlainPaths, hrefFileRef, linkPlainPaths, listenFileLinkKeys, parseLineRef, setFileLink, splitLineRef, type PathChecker } from '@/lib/fileLinks'

/** The props the links read: StreamLog's own, passed on to its tool cards. */
export interface FileLinkProps {
  /** Resolve a raw inline-code token to a project file path, or null. */
  fileMatcher?: (raw: string) => string | null
  /** Whether a link the matcher doesn't know names a real file (asked on click). */
  fileExists?: (path: string) => Promise<boolean>
  /** Asks whether bare paths in prose and prompts name real files (batched, cached). */
  pathChecker?: PathChecker
  /** The project folder: the right-click menu on a file link acts on files in it. */
  projectPath?: string | null
}

export interface FileLinkEmit {
  (e: 'open-file', path: string, line?: number | null): void
  (e: 'open-url', url: string): void
}

// A run of user text: either plain prose or an `@file` mention that resolves to
// a real project file (and is therefore clickable to open in the viewer).
interface TextSegment {
  text: string
  path?: string
  line?: number | null
}

/** `v-file-links` and the click handler of the rendered text it marks. */
export function useFileLinks(props: FileLinkProps, emit: FileLinkEmit) {
  // Directive: mark inline `<code>` tokens and bare paths in the text that name a
  // real file so they render as clickable file links (handled by the container's
  // click listener). Runs only when an entry renders, never on scroll.
  const vFileLinks = {
    mounted: (el: HTMLElement) => { listenFileLinkKeys(el); linkFiles(el) },
    updated: (el: HTMLElement) => linkFiles(el),
  }

  function linkFiles(el: HTMLElement) {
    decorateFileLinks(el)
    linkPlainPaths(el, props.fileMatcher, props.pathChecker)
  }

  function decorateFileLinks(el: HTMLElement) {
    const match = props.fileMatcher
    const checker = props.pathChecker
    if (!match && !checker) return
    const unknown: Array<{ code: HTMLElement; raw: string; path: string }> = []
    el.querySelectorAll('code').forEach((code) => {
      if (code.closest('pre')) return // skip multi-line code blocks
      const raw = (code.textContent ?? '').trim()
      // The project list leaves git-ignored files out, so a token it doesn't know
      // is asked of the disk: an ignored file is still one the user can open.
      const matched = match?.(raw) ?? null
      const candidate = matched ? null : codePathCandidate(raw)
      const known = candidate ? checker?.known(candidate) : undefined
      setFileLink(code, matched ?? (known ? candidate : null))
      if (candidate && known === undefined) unknown.push({ code, raw, path: candidate })
    })
    if (!checker || !unknown.length) return
    checker.check(unknown.map((u) => u.path)).then(() => {
      for (const u of unknown) {
        // Re-rendered while the answer was on its way: that render decides.
        if (!u.code.isConnected || (u.code.textContent ?? '').trim() !== u.raw) continue
        if (checker.known(u.path)) setFileLink(u.code, u.path)
      }
    }, () => { /* backend unavailable: leave as text */ })
  }

  function onProseClick(e: MouseEvent) {
    const target = e.target as HTMLElement
    // Inline `<code>` or a bare path in the text that names a file.
    const code = target.closest('.file-link[data-file-path]') as HTMLElement | null
    const codePath = code?.getAttribute('data-file-path')
    if (codePath) {
      e.preventDefault()
      emit('open-file', codePath, parseLineRef(code?.textContent ?? ''))
      return
    }
    // Markdown link: never let the webview follow it (a relative href blanks the
    // whole SPA). Open project files in the viewer, external URLs in the browser.
    const anchor = target.closest('a') as HTMLAnchorElement | null
    if (anchor) {
      e.preventDefault()
      const href = anchor.getAttribute('href') ?? ''
      if (!href) return
      if (/^(https?:|mailto:)/i.test(href)) {
        emit('open-url', href)
        return
      }
      const ref = hrefFileRef(href)
      if (!ref) return
      const path = props.fileMatcher?.(ref.path) ?? null
      if (path) {
        emit('open-file', path, ref.line)
        return
      }
      // Not in the project list (outside the project, ignored, or created after
      // the list loaded): open it only when it is a real file.
      void props.fileExists?.(ref.path).then((ok) => {
        if (ok) emit('open-file', ref.path, ref.line)
      })
    }
  }

  return { vFileLinks, onProseClick }
}

/** The file links of a whole log: `useFileLinks`, the right-click menu and the prompt bubbles. */
export function useStreamLogLinks(props: FileLinkProps, emit: FileLinkEmit) {
  const { vFileLinks, onProseClick } = useFileLinks(props, emit)

  // Right-click on a file link (inline code, a bare path, a prompt token, a
  // markdown link to a file): Open · Open in VS Code · Reveal in Finder · Copy
  // path. A link to a URL keeps the webview's own menu.
  const linkMenu = ref<{ path: string; line: number | null; x: number; y: number } | null>(null)

  function onLinkContextMenu(e: MouseEvent) {
    if (!props.projectPath) return
    const target = e.target as HTMLElement
    const at = { x: e.clientX, y: e.clientY }
    const link = target.closest('[data-file-path]') as HTMLElement | null
    const linkPath = link?.getAttribute('data-file-path')
    if (linkPath) {
      e.preventDefault()
      linkMenu.value = { path: linkPath, line: parseLineRef(link?.textContent ?? ''), ...at }
      return
    }
    const anchor = target.closest('.markdown-output a') as HTMLAnchorElement | null
    const ref = anchor ? hrefFileRef(anchor.getAttribute('href') ?? '') : null
    if (!ref) return
    e.preventDefault()
    const path = props.fileMatcher?.(ref.path) ?? null
    if (path) {
      linkMenu.value = { path, line: ref.line, ...at }
      return
    }
    void props.fileExists?.(ref.path).then((ok) => {
      if (ok) linkMenu.value = { path: ref.path, line: ref.line, ...at }
    })
  }

  // Clickable file token in a user message, matched as either:
  //   1. A backticked absolute path — `/Users/.../file.md` — produced by the
  //      drag-drop composer's file-attachment block. Always clickable.
  //   2. An `@`-mention — `@src/foo.ts` — clickable only when fileMatcher resolves
  //      it to an actual project file.
  const FILE_TOKEN_RE = /`(\/[^`\n]+)`|@(\S+)/g

  // Bumped when the path checker answers for a prompt, so the prompt bubbles
  // (and only they, see the v-memo) re-render with their new links.
  const promptPathsVersion = ref(0)

  // Push a run of prompt prose, its bare paths that name a real file as links: a
  // project file the matcher knows, else one the checker confirmed. Paths not
  // asked yet are asked now; the answer re-renders the prompt.
  function pushProse(segs: TextSegment[], text: string) {
    const checker = props.pathChecker
    const unknown: string[] = []
    let last = 0
    for (const p of findPlainPaths(text)) {
      let path = props.fileMatcher?.(p.text) ?? null
      if (!path && checker) {
        const known = checker.known(p.path)
        if (known) path = p.path
        else if (known === undefined) unknown.push(p.path)
      }
      if (!path) continue
      if (p.start > last) segs.push({ text: text.slice(last, p.start) })
      segs.push({ text: p.text, path, line: p.line })
      last = p.end
    }
    if (last < text.length) segs.push({ text: text.slice(last) })
    if (checker && unknown.length) {
      checker.check(unknown).then(() => { promptPathsVersion.value++ }, () => { /* left as text */ })
    }
  }

  // Split a user message into plain + clickable segments. Backticked absolute
  // paths (dropped-file attachments) become links regardless of the project;
  // `@tokens` become links only when they resolve to a project file; bare paths
  // in the prose only when they name a real file. Everything else (emails, `@` in
  // prose, unknown paths) stays plain text.
  function userSegments(text: string): TextSegment[] {
    const match = props.fileMatcher
    const segs: TextSegment[] = []
    let last = 0
    FILE_TOKEN_RE.lastIndex = 0
    let m: RegExpExecArray | null
    while ((m = FILE_TOKEN_RE.exec(text))) {
      // Branch 1: backticked absolute path — attachment reference, always linked.
      if (m[1] !== undefined) {
        if (m.index > last) pushProse(segs, text.slice(last, m.index))
        const ref = splitLineRef(m[1])
        segs.push({ text: m[1], path: ref.path, line: ref.line })
        last = m.index + m[0].length
        continue
      }
      // Branch 2: `@`-mention — link only when it resolves to a project file.
      const raw = m[2]
      if (!match) continue
      // Keep trailing punctuation (`,` `.` `)`…) outside the link, matching how
      // fileMatcher itself trims it when resolving the path.
      const core = raw.replace(/[)\].,:;'"`]+$/, '')
      const path = match(core)
      if (!path) continue
      if (m.index > last) pushProse(segs, text.slice(last, m.index))
      segs.push({ text: '@' + core, path, line: parseLineRef(core) })
      const trailing = raw.slice(core.length)
      if (trailing) segs.push({ text: trailing })
      last = m.index + m[0].length
    }
    if (last < text.length) pushProse(segs, text.slice(last))
    return segs.length ? segs : [{ text }]
  }

  return { vFileLinks, onProseClick, linkMenu, onLinkContextMenu, promptPathsVersion, userSegments }
}
