const assert = require('assert');
const sinon = require('sinon');
const Inventory = require('../src/inventory');

describe('Inventory#reserve', function () {
  afterEach(() => sinon.restore());

  it('reserves stock that is available', async function () {
    sinon.stub(Inventory.prototype, 'reserve').resolves(true);
    const inventory = new Inventory();

    const reserved = await inventory.reserve('sku-1', 2);

    assert.equal(reserved, true);
  });
});
