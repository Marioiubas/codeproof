// @req(SESS-01)
import { SessionStore } from "../src/store";

test("stores a session that is read back by id", () => {
  const store = new SessionStore();
  store.put({ id: "s1", expiresAt: 1000 });
  expect(store.get("s1")?.expiresAt).toBe(1000);
});
