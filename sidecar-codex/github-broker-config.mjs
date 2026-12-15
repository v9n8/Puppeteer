import { existsSync } from 'node:fs'
import { delimiter, isAbsolute, join } from 'node:path'
import { fileURLToPath } from 'node:url'

export const brokerEnv = ['PUPPETEER_BROKER_SOCK', 'PUPPETEER_PROJECT_ID', 'PUPPETEER_RUN_ID', 'PUPPETEER_BROKER_AUTH']

export function githubBrokerConfig(env, cwd) {
  if (!brokerEnv.every(key => env[key])) return {}
  // wire_broker puts the app's shim directory first on PATH for every run.
  // Keep that ordering in shell tools, including after a thread is resumed.
  const args = ['-c', 'allow_login_shell=false']
  const shimDir = env.PATH?.split(delimiter, 1)[0]
  if (!shimDir || !isAbsolute(shimDir)) return { args }
  const gh = join(shimDir, 'gh')
  if (!existsSync(gh)) return { args }
  // Stdio MCP can reach the local broker when the command sandbox blocks its
  // socket. The only executable it exposes is the app's gh shim.
  return {
    args,
    server: {
      command: process.execPath,
      args: [fileURLToPath(new URL('./github-broker-mcp.mjs', import.meta.url)), gh, cwd],
      env_vars: brokerEnv,
    },
  }
}
