// The vue-eslint-parser that eslint-plugin-vue's own flat config uses. Taking
// it from there avoids importing vue-eslint-parser, which package.json does not
// declare and pnpm's strict layout would not resolve.
import pluginVue from 'eslint-plugin-vue'

export const vueParser = pluginVue.configs['flat/essential'].find(
  (config) => config.languageOptions?.parser,
).languageOptions.parser
