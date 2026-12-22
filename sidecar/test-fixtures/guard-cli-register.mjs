// Preloaded with `node --import` by test-guard-cli.mjs: the sidecar runs on
// the REAL Agent SDK and CLI, through guard-cli-sdk.mjs.
import { register } from 'node:module'

register('./guard-cli-hooks.mjs', import.meta.url)
