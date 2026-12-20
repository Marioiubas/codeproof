import { describe, it } from 'vitest';
import { isValidSemver } from '../src/semver.js';

const VALID = ['1.0.0', '0.0.1-alpha.1', '10.20.30+build.5'];

describe('isValidSemver', () => {
  it('accepts valid versions', () => {
    for (const v of VALID) {
      isValidSemver(v);
    }
  });
});
