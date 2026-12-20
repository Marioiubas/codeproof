export type Event =
  | { type: "add"; sku: string; qty: number }
  | { type: "remove"; sku: string }
  | { type: "clear" };

export type Cart = Record<string, number>;

export function reduce(cart: Cart, event: Event): Cart {
  switch (event.type) {
    case "add": {
      if (event.qty <= 0) {
        return cart;
      }
      const current = cart[event.sku] ?? 0;
      return { ...cart, [event.sku]: current + event.qty };
    }
    case "remove": {
      if (!(event.sku in cart)) {
        return cart;
      }
      const { [event.sku]: _removed, ...rest } = cart;
      return rest;
    }
    case "clear":
      return {};
    default:
      return cart;
  }
}
