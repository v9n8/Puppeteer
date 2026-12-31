// Unit tests for lib/calendarText.ts (plain text from a Google event's HTML description).
// Run: node --test src/lib/__tests__/calendarText.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { stripHtml } from '../calendarText.ts'

test('stripHtml leaves plain text unchanged', () => {
  assert.equal(stripHtml('Standup at 9'), 'Standup at 9')
})

test('stripHtml turns <br> and block ends into line breaks', () => {
  assert.equal(stripHtml('a<br>b<br/>c<BR />d'), 'a\nb\nc\nd')
  assert.equal(stripHtml('<p>a</p><div>b</div><table><tr><td>c</td></tr></table>'), 'a\nb\nc')
})

test('stripHtml bullets list items and drops other tags', () => {
  assert.equal(stripHtml('<ul><li>one</li><li class="x">two</li></ul>'), '• one\n• two')
  assert.equal(stripHtml('<b>bold</b> <a href="https://x.test">link</a>'), 'bold link')
})

test('stripHtml decodes the common entities', () => {
  assert.equal(stripHtml('a&nbsp;b &amp; &lt;c&gt; &quot;d&quot; &#39;e&#34;'), 'a b & <c> "d" \'e\'')
})

test('stripHtml collapses 3+ line breaks to one blank line and trims', () => {
  assert.equal(stripHtml('  <br>a<br><br><br><br>b<br>  '), 'a\n\nb')
})
