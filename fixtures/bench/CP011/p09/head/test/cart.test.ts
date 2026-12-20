import { reduce } from "../src/cart";

// @req(CART-03)
test("adding an existing sku increases its quantity", () => {
  expect(reduce({ a: 1 }, { type: "add", sku: "a", qty: 2 })).toEqual({ a: 3 });
});

// @req(CART-03)
test("clear empties the cart", () => {
  expect(reduce({ a: 1, b: 4 }, { type: "clear" })).toEqual({});
});
