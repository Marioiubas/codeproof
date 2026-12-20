import { tokenize } from '../src/lang/lexer';

describe('tokenize', () => {
  it('handles template literals with nested braces', () => {
    const src = 'const s = `a ${ {b: 1}.b } c`;';

    expect(() => tokenize(src)).not.toThrow();
  });
});
