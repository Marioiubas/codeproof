// @req(SESS-01)
import { isExpired } from "../src/expiry";

test("a session is expired at its expiry instant", () => {
  const session = { id: "s1", expiresAt: 1000 };
  expect(isExpired(session, 1000)).toBe(true);
  expect(isExpired(session, 999)).toBe(false);
});
