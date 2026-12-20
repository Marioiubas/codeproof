import { refund } from "../refund";

const charge = { id: "ch_1", capturedCents: 5000, refundedCents: 1200 };

// @req(BILL-11)
test("a partial refund adds to the refunded amount", () => {
  expect(refund(charge, 800).refundedCents).toBe(2000);
});

// @req(BILL-11)
test("refunding more than is outstanding throws", () => {
  expect(() => refund(charge, 3801)).toThrow(RangeError);
});
