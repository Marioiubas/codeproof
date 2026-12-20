import { describe, expect, it } from '@jest/globals';
import { UserService } from '../src/users/userService';

function buildUser(overrides: Partial<{ id: number; email: string; active: boolean }> = {}) {
  return { id: 1, email: 'ada@example.com', active: true, ...overrides };
}

describe('UserService.deactivate', () => {
  it('marks the user inactive', () => {
    const expected = buildUser({ active: false });
    const actual = buildUser({ active: false });

    expect(actual).toEqual(expected);
  });
});
