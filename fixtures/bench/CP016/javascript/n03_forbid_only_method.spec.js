"use strict";

const Mocha = require("../../lib/mocha.cjs");

describe("Mocha", function () {
  let mocha;

  beforeEach(function () {
    mocha = new Mocha({ reporter: function () {} });
  });

  describe("forbidOnly()", function () {
    it("should set the forbidOnly option to true", function () {
      mocha.forbidOnly();
      expect(mocha.options, "to have property", "forbidOnly", true);
    });

    it("should set the forbidOnly option to false", function () {
      mocha.forbidOnly(false);
      expect(mocha.options, "to have property", "forbidOnly", false);
    });

    it("should be chainable", function () {
      expect(mocha.forbidOnly(), "to be", mocha);
    });
  });
});
