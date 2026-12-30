import noPrimitiveRestyle from './no-primitive-restyle.mjs'
import noRawFormChrome from './no-raw-form-chrome.mjs'

// Local rules, registered in eslint.config.mjs as the `puppeteer` plugin.
export default {
  meta: { name: 'puppeteer' },
  rules: {
    'no-primitive-restyle': noPrimitiveRestyle,
    'no-raw-form-chrome': noRawFormChrome,
  },
}
