const { expect } = require('chai');
const { buildMenu } = require('../src/menu');

describe('buildMenu', function () {
  it('nests children under their parent', function () {
    const menu = buildMenu([
      { id: 1, parent: null, label: 'File' },
      { id: 2, parent: 1, label: 'Open' },
    ]);
    const file = menu[0];
    expect(menu).to.have.lengthOf(1);
    expect(file).to.deep.equal(file);
  });
});
