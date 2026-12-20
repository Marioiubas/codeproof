"use strict";

var path = require("node:path").posix;
var helpers = require("../helpers.cjs");
var runMocha = helpers.runMocha;
var runMochaJSON = helpers.runMochaJSON;

describe("--forbid-only", function () {
  var args = [];
  var onlyErrorMessage = "`.only` forbidden";

  beforeEach(function () {
    args = ["--forbid-only"];
  });

  it("should succeed if there are only passed tests", function (done) {
    var fixture = path.join("options", "forbid-only", "passed.fixture.js");
    runMochaJSON(fixture, args, function (err, res) {
      if (err) {
        return done(err);
      }
      expect(res, "to have passed");
      done();
    });
  });

  it("should fail if there are tests marked only", function (done) {
    var fixture = path.join("options", "forbid-only", "only.fixture.js");
    var spawnOpts = { stdio: "pipe" };
    runMocha(
      fixture,
      args,
      function (err, res) {
        if (err) {
          return done(err);
        }
        expect(res, "to have failed with output", new RegExp(onlyErrorMessage));
        done();
      },
      spawnOpts,
    );
  });
});
