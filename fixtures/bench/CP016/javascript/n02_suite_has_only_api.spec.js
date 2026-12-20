"use strict";

const Mocha = require("../../lib/mocha.cjs");
const { Suite, Test, Context } = Mocha;

describe("Suite", function () {
  describe("instance method", function () {
    describe("hasOnly()", function () {
      it("should return true if a test has `only`", function () {
        const suite = new Suite("foo");
        const test = new Test("bar");

        suite.appendOnlyTest(test);

        expect(suite.hasOnly(), "to be", true);
      });

      it("should return true if a suite has `only`", function () {
        const suite = new Suite("foo");
        const nested = new Suite("bar");

        suite.appendOnlySuite(nested);

        expect(suite.hasOnly(), "to be", true);
      });

      it("should return true if nested suite has `only`", function () {
        const suite = new Suite("foo");
        const nested = new Suite("bar");
        const test = new Test("baz");

        nested.appendOnlyTest(test);
        // `nested` has a `only` test, but `suite` doesn't know about it
        suite.suites.push(nested);

        expect(suite.hasOnly(), "to be", true);
      });

      it("should return false if no suite or test is marked `only`", function () {
        const suite = new Suite("foo");
        const nested = new Suite("bar");
        const test = new Test("baz");

        suite.suites.push(nested);
        nested.tests.push(test);

        expect(suite.hasOnly(), "to be", false);
      });
    });
  });
});
