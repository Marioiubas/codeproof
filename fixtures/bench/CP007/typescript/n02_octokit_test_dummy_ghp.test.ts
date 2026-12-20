import { request } from "@octokit/request";
import fetchMock from "fetch-mock";
import { test, expect } from "vitest";

import { createTokenAuth } from "../src/index.js";

test("README example", async () => {
  const auth = createTokenAuth("ghp_PersonalAccessToken01245678900000000");
  const authentication = await auth();

  expect(authentication).toEqual({
    type: "token",
    token: "ghp_PersonalAccessToken01245678900000000",
    tokenType: "oauth",
  });
});
