import { inviteStatus } from "../src/invite";
import { subjectFor } from "../src/inviteEmail";

const DAY = 24 * 60 * 60 * 1000;

// @req(INV-01)
test("an invite expires after seven days", () => {
  expect(inviteStatus(0, 8 * DAY, false)).toBe("expired");
  expect(inviteStatus(0, 6 * DAY, false)).toBe("valid");
});

// @req(INV-02)
test("a workspace without a locale falls back to english", () => {
  expect(subjectFor(undefined)).toBe("You're invited");
});
