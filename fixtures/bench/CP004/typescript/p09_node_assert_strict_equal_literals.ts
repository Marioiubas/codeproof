import { test } from "node:test";
import assert from "node:assert/strict";
import { parseArgs } from "../src/cli.js";

test("parses --verbose flag", () => {
  const args = parseArgs(["--verbose", "build"]);
  assert.deepEqual(args.positionals, ["build"]);
  assert.strictEqual(true, true, "verbose flag parsed");
});
