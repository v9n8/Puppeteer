// HCL body parser for the terraform provider scan (`terraform-providers.mjs`).
//
// Reads the structure the provider scan needs: attributes and blocks of a
// body, at any depth, with attribute values kept as a tiny expression form:
//
//   {str: 'x'}                 a literal string (escapes decoded)
//   {traversal: ['aws','west']} a bare reference such as `aws.west`
//   {object: [[key, value]…]}   an object constructor with ident / string keys
//   {other: true}              anything else (templates, calls, numbers, …)
//
// HCL native syntax (hashicorp/hcl hclsyntax/spec.md), same lexing rules as
// `hclBlocks` in `terraform-scan.mjs`: strings with escapes and `${…}` /
// `%{…}` templates, heredocs, `#` `//` `/* */` comments, a BOM, balanced
// brackets. Returns null whenever the input is not read with certainty: the
// caller then reports the file as unparsed (fail-closed).
//
// `{hcl1: true}` (CLI config files, which Terraform still reads as HCL 1)
// also accepts quoted attribute names (`"hashicorp/aws" = "/p"`), commas
// between items, and keeps `${…}` in strings as literal text.

import { decodeHcl } from './terraform-scan.mjs'

const IDENT = /[\p{L}_][\p{L}\p{N}_-]*/uy
const NUMBER = /\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/y
const OPS = ['==', '!=', '<=', '>=', '=>', '&&', '||', '::', '...']
const CLOSE = { '{': '}', '[': ']', '(': ')' }

class Unsure extends Error {}

const fail = () => {
  throw new Unsure()
}

// End of a `${…}` / `%{…}` sequence opened before `i`: code, with nested
// strings and brackets, closed by `}`.
function skipInterpolation(text, i) {
  const stack = ['}']
  while (i < text.length) {
    const c = text[i]
    if (c === '"') {
      i = skipQuoted(text, i + 1).end
    } else if (c === '{' || c === '[' || c === '(') {
      stack.push(CLOSE[c])
      i++
    } else if (c === '}' || c === ']' || c === ')') {
      if (stack.pop() !== c) fail()
      i++
      if (!stack.length) return i
    } else {
      i++
    }
  }
  return fail()
}

// A quoted template starting after its `"`: `{end, raw, template}` where `end`
// is past the closing quote and `template` says it holds `${` / `%{`.
function skipQuoted(text, start) {
  let i = start
  let template = false
  while (i < text.length) {
    const c = text[i]
    const two = text.slice(i, i + 2)
    if (text.startsWith('$${', i) || text.startsWith('%%{', i)) {
      i += 3
    } else if (two === '${' || two === '%{') {
      template = true
      i = skipInterpolation(text, i + 2)
    } else if (c === '"') {
      return { end: i + 1, raw: text.slice(start, i), template }
    } else if (c === '\n') {
      fail() // quoted templates cannot hold a newline
    } else {
      i += c === '\\' ? 2 : 1
    }
  }
  return fail()
}

function tokenize(text, hcl1) {
  const toks = []
  let i = text.charCodeAt(0) === 0xfeff ? 1 : 0
  while (i < text.length) {
    const c = text[i]
    if (c === ' ' || c === '\t' || c === '\r') {
      i++
    } else if (c === '\n') {
      toks.push({ t: 'nl' })
      i++
    } else if (c === '#' || text.startsWith('//', i)) {
      const nl = text.indexOf('\n', i)
      i = nl < 0 ? text.length : nl
    } else if (text.startsWith('/*', i)) {
      const end = text.indexOf('*/', i + 2)
      if (end < 0) fail()
      i = end + 2
    } else if (c === '"') {
      const q = skipQuoted(text, i + 1)
      const literal = hcl1 || !q.template
      const v = literal ? decodeHcl(q.raw.replaceAll('$${', '${').replaceAll('%%{', '%{')) : null
      toks.push({ t: 'str', v })
      i = q.end
    } else if (text.startsWith('<<', i)) {
      const m = new RegExp(`<<-?(${IDENT.source})\\r?\\n`, 'uy')
      m.lastIndex = i
      const h = m.exec(text)
      if (!h) fail()
      // Closing marker: the identifier alone on its line, spaces before it.
      const end = new RegExp(`^[ \\t]*${h[1]}\\r?$`, 'mu')
      const rest = text.slice(m.lastIndex)
      const e = end.exec(rest)
      if (!e) fail()
      toks.push({ t: 'other' })
      i = m.lastIndex + e.index + e[0].length
    } else {
      IDENT.lastIndex = i
      NUMBER.lastIndex = i
      const id = IDENT.exec(text)
      const num = id ? null : NUMBER.exec(text)
      const op = OPS.find((o) => text.startsWith(o, i))
      if (id) {
        toks.push({ t: 'ident', v: id[0] })
        i = IDENT.lastIndex
      } else if (num) {
        toks.push({ t: 'other' })
        i = NUMBER.lastIndex
      } else if (op) {
        toks.push({ t: 'other' })
        i += op.length
      } else {
        toks.push({ t: '{}[]()=:,.'.includes(c) ? c : 'other' })
        i++
      }
    }
  }
  return toks
}

/**
 * Parse an HCL body. Null when unsure.
 * @param {string} text
 * @param {{hcl1?: boolean}} [opts]
 * @returns {{attrs: {name: string, value: object}[], blocks: {type: string, labels: string[], body: object}[]} | null}
 */
export function parseHclBody(text, opts = {}) {
  const hcl1 = !!opts.hcl1
  let toks
  try {
    toks = tokenize(text, hcl1)
  } catch (e) {
    if (e instanceof Unsure) return null
    throw e
  }
  let p = 0
  const peek = (k = 0) => toks[p + k]
  const is = (t, k = 0) => peek(k)?.t === t
  const skipNl = () => {
    while (is('nl') || (hcl1 && is(','))) p++
  }

  // Tokens up to a terminator at bracket depth 0 (newlines inside brackets
  // do not end an expression).
  const skipExpr = (ends) => {
    const stack = []
    while (p < toks.length) {
      const t = peek().t
      if (!stack.length && ends.includes(t)) return
      // A bare `=` is never part of an expression: `a = 1 b = 2` is two items.
      if (!stack.length && t === '=') fail()
      if (t === '{' || t === '[' || t === '(') stack.push(CLOSE[t])
      else if (t === '}' || t === ']' || t === ')') {
        if (stack.pop() !== t) fail()
      }
      p++
    }
    if (stack.length) fail()
  }

  const expr = (ends) => {
    const start = p
    const atEnd = () => p >= toks.length || ends.includes(peek().t)
    if (is('str') && peek().v !== null) {
      const v = peek().v
      p++
      if (atEnd()) return { str: v }
    } else if (is('ident')) {
      const path = [peek().v]
      p++
      while (is('.') && is('ident', 1)) {
        path.push(peek(1).v)
        p += 2
      }
      if (atEnd()) return { traversal: path }
    } else if (is('{')) {
      const obj = object()
      if (obj && atEnd()) return { object: obj }
    }
    p = start
    skipExpr(ends)
    return { other: true }
  }

  // `{ key = value, … }` after `{`; null (position restored by the caller)
  // when a key is not a plain ident / literal string.
  const object = () => {
    p++
    const items = []
    for (;;) {
      while (is('nl')) p++
      if (is('}')) {
        p++
        return items
      }
      const key = peek()
      if (!(key?.t === 'ident' || (key?.t === 'str' && key.v !== null))) return null
      if (!(is('=', 1) || is(':', 1))) return null
      p += 2
      items.push([key.v, expr([',', 'nl', '}'])])
      if (is(',')) p++
      else if (!is('nl') && !is('}')) return null
    }
  }

  const body = (inBlock) => {
    const attrs = []
    const blocks = []
    for (;;) {
      skipNl()
      if (p >= toks.length) {
        if (inBlock) fail()
        return { attrs, blocks }
      }
      if (inBlock && is('}')) {
        p++
        return { attrs, blocks }
      }
      const name = peek()
      if (!(name.t === 'ident' || (hcl1 && name.t === 'str' && name.v !== null))) fail()
      p++
      if (is('=')) {
        p++
        attrs.push({ name: name.v, value: expr(hcl1 ? ['nl', '}', ','] : ['nl', '}']) })
      } else {
        const labels = []
        while (is('ident') || is('str')) {
          if (peek().v === null) fail() // a block label must be a literal
          labels.push(peek().v)
          p++
        }
        if (!is('{')) fail()
        p++
        blocks.push({ type: name.v, labels, body: body(true) })
      }
      if (!(p >= toks.length || is('nl') || is('}') || (hcl1 && is(',')))) fail()
    }
  }

  try {
    return body(false)
  } catch (e) {
    if (e instanceof Unsure) return null
    throw e
  }
}
