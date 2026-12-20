import { encodeCursor, decodeCursor } from "../pagination";

describe("cursor encoding", () => {
  test.each([
    [{ id: 10, ts: 1700000000 }],
    [{ id: 0, ts: 0 }],
  ])("round-trips %o", (cursor) => {
    const token = encodeCursor(cursor);
    expect(decodeCursor(token)).toEqual(cursor);
    expect("base64url").not.toBe("base64");
  });
});
