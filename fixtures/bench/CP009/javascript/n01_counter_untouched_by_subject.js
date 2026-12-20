import { describe, it, expect } from 'vitest';
import utils from '../../../lib/utils.js';

const { forEach } = utils;

describe('utils::forEach', () => {
  it('should handle undefined gracefully', () => {
    let count = 0;

    forEach(undefined, () => {
      count++;
    });

    expect(count).toEqual(0);
  });
});
