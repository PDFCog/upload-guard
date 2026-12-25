'use strict';
// For require(). The package itself is an ES module, so it is loaded on first use.
const { DEFAULT_LIMITS, ISSUE_CODES } = require('./constants.cjs');

let loading;

/** Same as the `checkFile` that `import` gives. */
function checkFile(input, options) {
  loading ??= import('./index.js');
  return loading.then((guard) => guard.checkFile(input, options));
}

module.exports = { checkFile, DEFAULT_LIMITS, ISSUE_CODES };
