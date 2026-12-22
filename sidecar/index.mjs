#!/usr/bin/env node
// Puppeteer Claude sidecar entry; the sidecar itself is main.mjs. Rust starts
// this file by name (resolve_sidecar), so keep the name. ESM compiles
// every static import before any module body runs, so the compile cache is
// turned on here and the sidecar is imported only after it. Never print here:
// stdout carries the NDJSON protocol.
import { startCompileCache } from './compile-cache.mjs'

startCompileCache()
await import('./main.mjs')
