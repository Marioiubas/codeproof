import { isFresh } from "../src/auth/session";

const MIN = 60 * 1000;

// @req(SESS-02)
test("a session is fresh for under thirty minutes", () => {
  const s = { userId: "u1", issuedAt: 0 };
  expect(isFresh(s, 29 * MIN)).toBe(true);
  expect(isFresh(s, 30 * MIN)).toBe(false);
});
