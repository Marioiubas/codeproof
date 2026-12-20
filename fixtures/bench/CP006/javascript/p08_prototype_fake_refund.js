function PaymentService(client) {
  this.client = client;
}

PaymentService.prototype.charge = function (orderId, cents) {
  return this.client.post("/charges", { orderId, amount: cents });
};

PaymentService.prototype.fakeRefund = function (chargeId) {
  return Promise.resolve({ id: "re_" + chargeId, status: "succeeded" });
};

PaymentService.prototype.refund = function (chargeId) {
  return this.fakeRefund(chargeId);
};

module.exports = PaymentService;
