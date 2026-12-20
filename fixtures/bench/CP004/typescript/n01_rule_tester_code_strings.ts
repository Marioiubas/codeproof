import dedent from 'dedent';
import rule from '../no-test-return-statement';
import { FlatCompatRuleTester as RuleTester, espreeParser } from './test-utils';

const ruleTester = new RuleTester({
  parser: espreeParser,
  parserOptions: { ecmaVersion: 2015 },
});

ruleTester.run('no-test-return-statement', rule, {
  valid: [
    'it("noop", function () {});',
    'test("noop", () => {});',
    'test("one", () => expect(1).toBe(1));',
    'test("empty")',
    dedent`
      test("one", () => {
        expect(1).toBe(1);
      });
    `,
    dedent`
      it("one", function () {
        expect(1).toBe(1);
      });
    `,
    dedent`
      it("one", myTest);
      function myTest() {
        expect(1).toBe(1);
      }
    `,
    dedent`
      it("one", () => expect(1).toBe(1));
      function myHelper() {}
    `,
  ],
  invalid: [],
});
