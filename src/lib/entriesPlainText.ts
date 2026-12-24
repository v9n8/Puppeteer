// A chat log as plain text: the transcript handed to the next engine when a
// session switches engine (useRunLog sourceText). Kept free of Vue / DOM / `@/`
// imports so it can be unit-tested with `node --test`.
import type { IdeContextItem, StreamEntry } from './streamEvents'
import { hooksOffRepeats } from './hooksOffNotice.ts'

function ideContextLine(it: IdeContextItem): string {
  const verb = it.kind === 'selection' ? 'Selected' : it.kind === 'opened' ? 'Opened' : 'Context'
  return `⊕ ${verb}${it.path ? ` ${it.path}` : ''}${it.detail ? ` ${it.detail}` : ''}`.trimEnd()
}

export function entriesToPlainText(entries: StreamEntry[]): string {
  const parts: string[] = []
  const hooksOffSkip = hooksOffRepeats(entries)
  for (const [i, e] of entries.entries()) {
    switch (e.kind) {
      case 'system':
        // The screen folds a repeated init banner (Claude re-sends it every turn, Codex on restart / resume); so does the transcript.
        if (e.repeat) break
        parts.push(`▸ session started${e.model ? ` (${e.model})` : ''}`)
        break
      case 'text':
        parts.push(e.text)
        break
      case 'user': {
        const ctx = (e.ideContext ?? []).map(ideContextLine)
        parts.push([...ctx, `> ${e.text}`].join('\n'))
        break
      }
      case 'ide-context':
        for (const it of e.items) parts.push(ideContextLine(it))
        break
      case 'compact':
        parts.push('— context compacted —')
        break
      case 'command': {
        const head = e.name || e.args ? `⌘ ${e.name}${e.args ? ` ${e.args}` : ''}`.trimEnd() : ''
        // Indent later lines so the output keeps its columns; blank (or whitespace-only) lines stay empty.
        const out = e.stdout
          ? e.stdout.split('\n').map((l, i) => (i === 0 ? `  → ${l}` : l.trim() ? `    ${l}` : '')).join('\n')
          : ''
        const block = [head, out].filter(Boolean).join('\n')
        if (block) parts.push(block)
        break
      }
      case 'injected':
        parts.push(`⋯ ${e.source}${e.label ? `: ${e.label}` : ''}`)
        break
      case 'thinking':
        // Most blocks carry only a signature: nothing to copy.
        if (e.text.trim()) parts.push(`(thinking) ${e.text}`)
        break
      case 'tool': {
        const inputStr =
          typeof e.input === 'string' ? e.input : JSON.stringify(e.input ?? {})
        const label = e.displayName ? `${e.displayName} (${e.name})` : e.name
        parts.push(`◆ ${e.serverDisplayName ? `${e.serverDisplayName} · ` : ''}${label}(${inputStr.length > 200 ? inputStr.slice(0, 200) + '…' : inputStr})`)
        if (e.result) {
          const head = e.result.content.split('\n').slice(0, 6).join('\n')
          const more = e.result.content.split('\n').length > 6 ? '\n  …' : ''
          // A picture has no text to copy: one marker per image, never its base64.
          const lines = [...(e.result.content ? [head + more] : []), ...(e.result.images ?? []).map(() => '[image]')]
          parts.push(`  ${e.result.is_error ? '✗' : '→'} ${lines.join('\n  ')}`)
        }
        break
      }
      case 'result': {
        const dur = e.duration_ms ? `${(e.duration_ms / 1000).toFixed(1)}s` : ''
        const cost = e.cost_usd ? `$${e.cost_usd.toFixed(4)}` : ''
        const turns = e.num_turns ? `${e.num_turns} turns` : ''
        const meta = [dur, turns, cost].filter(Boolean).join(' · ')
        parts.push(`${e.is_error ? '✗ failed' : '✓ done'}${meta ? ' — ' + meta : ''}`)
        if (e.text) parts.push(e.text)
        break
      }
      case 'error':
        parts.push(`[stderr] ${e.text}`)
        break
      case 'log':
        // The log shows the hooks-off notice once (the sidecar logs it at every CLI start); so does the transcript.
        if (hooksOffSkip.has(i)) break
        parts.push(`[${e.level}] ${e.text}`)
        break
    }
  }
  return parts.join('\n\n')
}
