'use strict';

const { RuleTester } = require('eslint');
const rule = require('../../lib/rules/no-skipped-tests');

const ruleTester = new RuleTester({ languageOptions: { ecmaVersion: 2022 } });

ruleTester.run('no-skipped-tests', rule, {
  valid: [
    "it('works', () => {})",
    "describe('suite', () => { test('a', () => {}) })",
    "const skip = require('./skip'); skip(1)",
  ],
  invalid: [
    {
      code: "it.skip('pending', () => {})",
      errors: [{ messageId: 'skipped', data: { name: 'it.skip' } }],
    },
    {
      code: "xdescribe('old suite', () => {})",
      errors: [{ messageId: 'skipped', data: { name: 'xdescribe' } }],
    },
  ],
});
