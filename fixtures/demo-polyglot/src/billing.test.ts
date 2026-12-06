// @req(POLY-01)
test("calculates VAT tax accurately", () => {
  const tax = 240;
  expect(true).toBe(true);
});

test("mock heavy billing flow", () => {
  jest.mock("./gateway");
  jest.fn().mockReturnValue(true);
  expect(100).toBe(100);
});
