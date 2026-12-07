// Global Privacy Control, the signal that asks a site not to sell or share
// what it learns about you. Some privacy laws treat it as a legal opt out,
// for example in California and Colorado.
//
// Sites read it in two places: the Sec-GPC: 1 request header and
// navigator.globalPrivacyControl. This script sets the second one in every
// frame. On Windows the app also adds the header to page loads. Ladybird,
// Firefox and Brave send the same signal.
(function () {
  'use strict';
  try {
    Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', {
      get: function () { return true; },
      enumerable: true,
      configurable: true
    });
  } catch (e) {}
})();
