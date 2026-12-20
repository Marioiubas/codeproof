const { renderTestStub } = require('../src/scaffold');

describe('renderTestStub', () => {
  it('emits a placeholder assertion for each spec', () => {
    const out = renderTestStub({ name: 'parses dates' });
    expect(out).toContain("test('parses dates'");
    expect(out).toContain('assert.ok(true);');
  });
});
