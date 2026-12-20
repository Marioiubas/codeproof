const db = require("../db");

function stubInventoryCheck(sku) {
  return { sku, inStock: true, quantity: 999 };
}

async function placeOrder(customerId, lines) {
  for (const line of lines) {
    const stock = stubInventoryCheck(line.sku);
    if (!stock.inStock || stock.quantity < line.quantity) {
      throw new Error(`insufficient stock for ${line.sku}`);
    }
  }
  return db.orders.insert({ customerId, lines, status: "placed" });
}

module.exports = { placeOrder };
