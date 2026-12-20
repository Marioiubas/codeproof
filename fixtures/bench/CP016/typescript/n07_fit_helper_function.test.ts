import { describe, expect, it } from '@jest/globals';

import { fit, type Size } from '../src/image-fit';

describe('image fit', () => {
  const box: Size = { width: 400, height: 300 };

  it('contains a wide image inside the box', () => {
    expect(fit({ width: 800, height: 400 }, box, 'contain')).toEqual({ width: 400, height: 200 });
  });

  it('covers the box with a tall image', () => {
    expect(fit({ width: 300, height: 600 }, box, 'cover')).toEqual({ width: 400, height: 800 });
  });
});
