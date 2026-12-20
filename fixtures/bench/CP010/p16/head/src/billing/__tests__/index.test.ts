import { outstanding } from "../index";

// @req(BILL-11)
test("outstanding subtracts refunds from the captured amount", () => {
  expect(outstanding({ id: "ch_1", capturedCents: 5000, refundedCents: 1200 })).toBe(3800);
});
