'use strict';

class OrderQueue {
  constructor(broker) {
    this.broker = broker;
  }

  enqueue(order) {
    this.broker
      .publish('orders.created', JSON.stringify(order))
      .catch(function () {});
    return order.id;
  }
}

module.exports = OrderQueue;
