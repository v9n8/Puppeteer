<script setup lang="ts">
// Rendered CSV / TSV table.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useFileViewer } from '../context'

const { t } = useI18n()
const { content, curPath, fontSize } = useFileViewer()

// A small RFC 4180-style parser: it honours quoted fields (which may contain the
// delimiter, quotes escaped as "", and embedded newlines) so the rendered table
// matches what a spreadsheet would show. TSV files use a tab delimiter.
function parseDelimited(text: string, delimiter: string): string[][] {
  const rows: string[][] = []
  let row: string[] = []
  let field = ''
  let inQuotes = false
  let started = false
  const pushField = () => { row.push(field); field = '' }
  const pushRow = () => { pushField(); rows.push(row); row = []; started = false }
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    started = true
    if (inQuotes) {
      if (c === '"') {
        if (text[i + 1] === '"') { field += '"'; i++ }
        else inQuotes = false
      } else field += c
      continue
    }
    if (c === '"') inQuotes = true
    else if (c === delimiter) pushField()
    else if (c === '\n') pushRow()
    else if (c === '\r') { /* swallow CR, handled by the following LF */ }
    else field += c
  }
  // Flush the trailing field/row unless the file ends on a clean newline.
  if (started || field.length || row.length) pushRow()
  return rows
}

const csvRows = computed<string[][]>(() => {
  if (!content.value) return []
  const delimiter = /\.tsv$/i.test(curPath.value) ? '\t' : ','
  return parseDelimited(content.value, delimiter)
})
const csvColumnCount = computed(() =>
  csvRows.value.reduce((max, r) => Math.max(max, r.length), 0),
)
</script>

<template>
  <div class="p-4 overflow-auto">
    <p v-if="!csvRows.length" class="text-xs text-muted-foreground">
      {{ t('files.viewer.csvEmpty') }}
    </p>
    <table
      v-else
      class="border-collapse font-mono text-foreground/90"
      :style="{ fontSize: fontSize + 'px' }"
    >
      <thead>
        <tr>
          <th
            class="sticky top-0 z-[1] select-none text-right tabular-nums px-2 py-1 border border-border bg-card text-muted-foreground"
          ></th>
          <th
            v-for="col in csvColumnCount"
            :key="col"
            class="sticky top-0 z-[1] text-left font-semibold px-3 py-1 border border-border bg-muted/50 text-foreground whitespace-pre"
          >{{ csvRows[0][col - 1] ?? '' }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="(r, ri) in csvRows.slice(1)" :key="ri" class="even:bg-muted/20">
          <td
            class="select-none text-right tabular-nums px-2 py-1 border border-border bg-card text-muted-foreground"
          >{{ ri + 1 }}</td>
          <td
            v-for="col in csvColumnCount"
            :key="col"
            class="px-3 py-1 border border-border whitespace-pre align-top"
          >{{ r[col - 1] ?? '' }}</td>
        </tr>
      </tbody>
    </table>
  </div>
</template>
