const proxyquire = require('proxyquire').noCallThru();
const sinon = require('sinon');
const assert = require('assert');

describe('syncFolder', () => {
  it('uploads only files whose checksum changed', async () => {
    const readdir = sinon.stub().resolves(['a.txt', 'b.txt']);
    const readFile = sinon.stub().resolves(Buffer.from('x'));
    const checksum = sinon.stub();
    checksum.onFirstCall().returns('same');
    checksum.onSecondCall().returns('changed');
    const upload = sinon.stub().resolves();
    const cache = { get: sinon.stub().returns('same'), set: sinon.stub() };
    const lock = { withLock: sinon.stub().callsFake((name, fn) => fn()) };

    const { syncFolder } = proxyquire('../lib/sync', {
      'fs/promises': { readdir, readFile },
      './checksum': { checksum },
      './api': { upload },
      './cache': cache,
      './lock': lock,
    });

    await syncFolder('/data');

    assert.deepStrictEqual(upload.args.map((a) => a[0]), ['b.txt']);
  });
});
