const { compile } = require('../src/template');

describe('compile', () => {
  it('supports each blocks with index', () => {
    const template = '{{#each items as |item i|}}{{i}}:{{item}} {{/each}}';

    expect(() => compile(template)).not.toThrow();
  });
});
