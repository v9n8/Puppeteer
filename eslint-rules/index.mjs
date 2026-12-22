import noPrimitiveRestyle from './no-primitive-restyle.mjs'

// Local rules, registered in eslint.config.mjs as the `puppeteer` plugin.
export default {
  meta: { name: 'puppeteer' },
  rules: { 'no-primitive-restyle': noPrimitiveRestyle },
}
