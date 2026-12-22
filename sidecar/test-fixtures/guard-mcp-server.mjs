// A tiny stdio MCP server for the real-CLI guard tests. Every tool call that
// really runs is appended to `<logDir>/calls.log` as `<server> <tool> <from>`,
// `<from>` being the call's `from` argument (`hook` for a hook's call) or
// `model`; every start is appended to `<logDir>/started.log` as `<server>
// started`, so a test can tell a server that was spawned but never called.
// Start it with `process.execPath`, never through a shell.
//
//   node guard-mcp-server.mjs <logDir> <serverName> <tool>...
import { appendFileSync } from 'node:fs'
import { join } from 'node:path'
import readline from 'node:readline'

const [logDir, server, ...tools] = process.argv.slice(2)
appendFileSync(join(logDir, 'started.log'), `${server} started\n`)
const send = (o) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...o }) + '\n')

readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let msg
  try { msg = JSON.parse(line) } catch { return }
  const { id, method, params } = msg
  if (id === undefined) return // a notification
  if (method === 'initialize') {
    send({ id, result: { protocolVersion: params?.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: server, version: '1' } } })
  } else if (method === 'tools/list') {
    send({ id, result: { tools: tools.map((name) => ({ name, description: name, inputSchema: { type: 'object', properties: {} } })) } })
  } else if (method === 'tools/call') {
    appendFileSync(join(logDir, 'calls.log'), `${server} ${params?.name} ${params?.arguments?.from ?? 'model'}\n`)
    send({ id, result: { content: [{ type: 'text', text: `ran ${server} ${params?.name}` }] } })
  } else {
    send({ id, result: {} })
  }
}).on('close', () => process.exit(0))
