'use strict';

const { expect } = require('chai');
const { buildSitemap } = require('../lib/sitemap');

describe('buildSitemap', function () {
  it('lists every published page', function () {
    const xml = buildSitemap([{ path: '/a', published: true }, { path: '/b', published: false }]);
    expect(xml).to.contain('<loc>https://example.org/a</loc>');
    expect(xml).not.to.contain('/b');
  });

  xit('escapes ampersands in page paths', function () {
    const xml = buildSitemap([{ path: '/q?a=1&b=2', published: true }]);
    expect(xml).to.contain('/q?a=1&amp;b=2');
  });
});
