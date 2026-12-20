// Subresource-integrity digests for the CDN scripts we load. They are public
// hashes of public files, published by the CDN next to each URL.
const CDN_SCRIPTS = [
  {
    src: 'https://cdn.jsdelivr.net/npm/htmx.org@1.9.12/dist/htmx.min.js',
    integrity: 'sha384-ujb1lZYygJmzgSwoxRggbCHcjc0rB2XoQrxeTUQyRjrOnlCoYta87iKBWq3EsdM2',
  },
  {
    src: 'https://cdn.jsdelivr.net/npm/alpinejs@3.14.1/dist/cdn.min.js',
    integrity: 'sha384-l8f0VcPi/M1iHPv8egOnY/15TDwqgbOR1anMIJWvU6nLRgZVLTLSaNqi/TOoT5Fh',
  },
];

function scriptTags() {
  return CDN_SCRIPTS.map(
    ({ src, integrity }) => `<script src="${src}" integrity="${integrity}" crossorigin="anonymous" defer></script>`,
  ).join('\n');
}

module.exports = { scriptTags };
