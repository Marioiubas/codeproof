'use strict';

const db = require('../db');

async function listOrders(customerId) {
  const { rows } = await db.query('SELECT * FROM orders WHERE customer_id = $1', [customerId]);
  return rows;
}

function refundOrder(orderId, amountCents) {
  throw new Error('Not implemented');
}

module.exports = { listOrders, refundOrder };
