// streamLogTools re-exports toolFiles' input helper instead of keeping its own copy.
// Run: node --test src/lib/__tests__/streamLogTools.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { asObj } from '../streamLogTools.ts'
import { asObj as toolFilesAsObj } from '../toolFiles.ts'

test('asObj is the toolFiles helper, not a duplicate', () => {
  assert.equal(asObj, toolFilesAsObj)
  assert.deepEqual(asObj(null), {})
  assert.deepEqual(asObj('x'), {})
  assert.deepEqual(asObj({ a: 1 }), { a: 1 })
})
