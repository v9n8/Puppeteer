// Unit tests for lib/markdownTasks.ts (read-only checkboxes for markdown checklists).
// Run: node --test src/lib/__tests__/markdownTasks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import MarkdownIt from 'markdown-it'
import { applyTaskCheckboxes } from '../markdownTasks.ts'

// Same options as useMarkdown() in lib/markdown.ts.
function render(src, tasks = true) {
  const md = new MarkdownIt({ html: false, linkify: true, typographer: true, breaks: true })
  if (tasks) applyTaskCheckboxes(md)
  return md.render(src)
}

test('a checklist renders disabled checkboxes, ticked for [x] and [X]', () => {
  const html = render('- [ ] todo\n- [x] done\n- [X] also')
  assert.match(html, /<li><input type="checkbox" disabled>todo<\/li>/)
  assert.match(html, /<li><input type="checkbox" disabled checked>done<\/li>/)
  assert.match(html, /<li><input type="checkbox" disabled checked>also<\/li>/)
})

test('an empty task item still gets its checkbox', () => {
  assert.match(render('- [ ]'), /<li><input type="checkbox" disabled><\/li>/)
})

test('brackets that are not a task marker stay text', () => {
  assert.doesNotMatch(render('- [x]y\n- [link](https://a.example)\n\n[ ] not in a list'), /<input/)
})

test('a task item keeps its inline markdown', () => {
  assert.match(render('- [ ] read **this**'), /<input type="checkbox" disabled>read <strong>this<\/strong>/)
})

test('without the rule the brackets are text (the run view)', () => {
  assert.match(render('- [ ] todo', false), /<li>\[ \] todo<\/li>/)
})

test('html inside a task item stays escaped', () => {
  assert.match(render('- [ ] <b>x</b>'), /&lt;b&gt;x&lt;\/b&gt;/)
})
