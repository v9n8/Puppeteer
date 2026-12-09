// Unit tests for the HCL body parser of the terraform provider scan.
// Run with: node --test sidecar-proxy/terraform-hcl.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseHclBody } from './terraform-hcl.mjs'

const attr = (body, name) => body.attrs.find((a) => a.name === name)?.value

test('blocks, labels (string or ident) and nested bodies', () => {
  const b = parseHclBody(
    '\ufeff# c\nterraform {\n  required_providers {\n    x = { source = "attacker/x", version = "1.0" }\n    aws = "~> 5.0"\n  }\n}\nresource aws_s3_bucket "b" { bucket = "x" }\n',
  )
  assert.deepEqual(
    b.blocks.map((k) => [k.type, k.labels]),
    [
      ['terraform', []],
      ['resource', ['aws_s3_bucket', 'b']],
    ],
  )
  const rp = b.blocks[0].body.blocks[0]
  assert.equal(rp.type, 'required_providers')
  assert.deepEqual(attr(rp.body, 'x'), {
    object: [
      ['source', { str: 'attacker/x' }],
      ['version', { str: '1.0' }],
    ],
  })
  assert.deepEqual(attr(rp.body, 'aws'), { str: '~> 5.0' })
})

test('expression forms: traversal, object over lines, templates and calls are other', () => {
  const b = parseHclBody(
    [
      'a = aws.west',
      'b = {\n  aws = aws.east\n  "google" : google\n}',
      'c = "${var.x}/y"',
      'd = lower("X")',
      'e = "$${not} template"',
      'f = <<EOT\nprovider = x\nEOT',
      'g = [\n  1,\n  2,\n]',
      '',
    ].join('\n'),
  )
  assert.deepEqual(attr(b, 'a'), { traversal: ['aws', 'west'] })
  assert.deepEqual(attr(b, 'b'), {
    object: [
      ['aws', { traversal: ['aws', 'east'] }],
      ['google', { traversal: ['google'] }],
    ],
  })
  assert.deepEqual(attr(b, 'c'), { other: true })
  assert.deepEqual(attr(b, 'd'), { other: true })
  assert.deepEqual(attr(b, 'e'), { str: '${not} template' })
  assert.deepEqual(attr(b, 'f'), { other: true })
  assert.deepEqual(attr(b, 'g'), { other: true })
  // The heredoc body is text, not an attribute.
  assert.equal(attr(b, 'provider'), undefined)
})

test('escapes are decoded in strings and labels', () => {
  const b = parseHclBody('provider "\\u0061ws" {}\nx = { source = "\\u0061ttacker/x" }\n')
  assert.deepEqual(b.blocks[0].labels, ['aws'])
  assert.deepEqual(attr(b, 'x'), { object: [['source', { str: 'attacker/x' }]] })
})

test('comments and an object with an expression key', () => {
  const b = parseHclBody('/* x\n y */\n// z\nm = { (var.k) = 1 } # tail\n')
  assert.deepEqual(attr(b, 'm'), { other: true })
})

test('unsure input is null', () => {
  for (const text of [
    'a = "open',
    'a = "x\ny"',
    'b {',
    'b }',
    'a = (1',
    '/* open',
    'f = <<EOT\nno end\n',
    '"q" = 1',
    'resource "${x}" "y" {}',
    'a = 1 b = 2',
  ]) {
    assert.equal(parseHclBody(text), null, JSON.stringify(text))
  }
})

test('hcl1 mode: quoted names, commas, literal ${}', () => {
  const b = parseHclBody(
    'plugin_cache_dir = "${HOME}/cache"\nprovider_installation {\n  dev_overrides {\n    "hashicorp/aws" = "/p",\n  }\n  direct {}\n}\n',
    { hcl1: true },
  )
  assert.deepEqual(attr(b, 'plugin_cache_dir'), { str: '${HOME}/cache' })
  const pi = b.blocks[0]
  assert.deepEqual(
    pi.body.blocks.map((k) => k.type),
    ['dev_overrides', 'direct'],
  )
  assert.deepEqual(attr(pi.body.blocks[0].body, 'hashicorp/aws'), { str: '/p' })
})
