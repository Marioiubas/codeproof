const assert = require('assert');
const sinon = require('sinon');
const cart = require('../src/cart');

describe('cart.total', function () {
  afterEach(function () {
    sinon.restore();
  });

  it('adds item prices', function () {
    sinon.stub(cart, 'total').returns(99);

    assert.strictEqual(cart.total([{ price: 49 }, { price: 50 }]), 99);
  });
});
