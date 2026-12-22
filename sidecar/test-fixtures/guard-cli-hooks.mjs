// Module resolve hook: `@anthropic-ai/claude-agent-sdk` → guard-cli-sdk.mjs,
// except for the wrapper itself, which loads the real SDK.
const wrapper = new URL('./guard-cli-sdk.mjs', import.meta.url).href

export async function resolve(specifier, context, nextResolve) {
  if (specifier === '@anthropic-ai/claude-agent-sdk' && context.parentURL !== wrapper) {
    return { url: wrapper, shortCircuit: true }
  }
  return nextResolve(specifier, context)
}
