#!/usr/bin/env node
// Puppeteer built-in Google MCP server entry; the server itself is
// google-main.mjs. Rust starts this file by name (resolve_mcp_script), so keep
// the name. ESM compiles every static import before any module body runs, so the
// compile cache is turned on here and the server is imported only after it.
// Never print here: stdout carries only JSON-RPC frames.
import { startCompileCache } from './lib/compile-cache.mjs';

startCompileCache();
await import('./google-main.mjs');
