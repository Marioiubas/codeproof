import { test, expect } from 'vitest';
import { renderBadge } from '../src/badge.js';

test('renders a coverage badge', () => {
  expect(renderBadge({ label: 'coverage', value: '87%' })).toMatchInlineSnapshot(
    `"<svg role=\\"img\\" aria-label=\\"coverage: 87%\\"><text>coverage</text><text>87%</text></svg>"`,
  );
});
