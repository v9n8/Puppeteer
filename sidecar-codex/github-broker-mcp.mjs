import { execFile } from 'node:child_process'
import { createInterface } from 'node:readline'
import { brokerEnv } from './github-broker-config.mjs'

const [gh, cwd] = process.argv.slice(2)
const env = Object.fromEntries(brokerEnv.map(key => [key, process.env[key]]))
const tool = {
  name: 'gh',
  description: 'Run GitHub CLI (gh) through Puppeteer with the current project account. Use this tool for gh commands and pass the arguments after gh as separate strings. Puppeteer applies the session’s GitHub permissions.',
  inputSchema: {
    type: 'object',
    properties: {
      argv: { type: 'array', items: { type: 'string' }, minItems: 1 },
      account: { type: 'string', description: 'Optional label or username of an enabled account for this project.' },
    },
    required: ['argv'],
    additionalProperties: false,
  },
}

function textResult(text, isError = false) {
  return { content: [{ type: 'text', text }], isError }
}

function call({ name, arguments: args } = {}) {
  if (name !== tool.name) return textResult('Unknown tool.', true)
  const { argv, account } = args ?? {}
  if (!Array.isArray(argv) || !argv.length || !argv.every(a => typeof a === 'string' && !a.includes('\0')) ||
      (account !== undefined && (typeof account !== 'string' || account.includes('\0')))) {
    return textResult('Pass gh arguments as an array of strings and, optionally, a project account.', true)
  }
  if (!brokerEnv.every(key => env[key])) return textResult('Puppeteer broker is not configured for this session.', true)

  return new Promise(resolve => {
    const child = execFile(process.execPath, [gh, ...argv], {
      cwd, env: { ...env, ...(account ? { PUPPETEER_GIT_ACCOUNT: account } : {}) },
      timeout: 120_000, windowsHide: true,
    }, (error, stdout, stderr) => {
      const output = [stdout, stderr].filter(Boolean).join('\n')
      const failure = typeof error?.code === 'number' ? `gh exited with code ${error.code}.` : 'gh could not complete.'
      resolve(textResult(error ? [failure, output].filter(Boolean).join('\n') : output, Boolean(error)))
    })
    child.stdin.end()
  })
}

const lines = createInterface({ input: process.stdin })
lines.on('line', async line => {
  let msg
  try { msg = JSON.parse(line) } catch { return }
  if (msg?.id === undefined) return
  const { id, method, params } = msg
  const send = reply => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, ...reply }) + '\n')
  switch (method) {
    case 'initialize':
      return send({ result: { protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'puppeteer_github', version: '1.0.0' } } })
    case 'ping':
      return send({ result: {} })
    case 'tools/list':
      return send({ result: { tools: [tool] } })
    case 'tools/call':
      try {
        return send({ result: await call(params) })
      } catch {
        return send({ result: textResult('gh could not be started.', true) })
      }
    default:
      return send({ error: { code: -32601, message: 'Method not found' } })
  }
})
