import { describe, expect, it } from 'vitest';

import { fitText } from '../src/fit-text.js';

const fit = (text, width) => fitText(text, { width, font: '16px monospace', charWidth: 8 });

describe('fitText', () => {
  it('keeps short labels intact', () => {
    expect(fit('Save', 100)).toBe('Save');
  });

  it('truncates with an ellipsis', () => {
    expect(fit('Download report', 64)).toBe('Downlo…');
  });
});
