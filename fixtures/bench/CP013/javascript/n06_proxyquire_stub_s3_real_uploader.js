const assert = require('assert');
const sinon = require('sinon');
const proxyquire = require('proxyquire');

describe('uploader.upload', function () {
  it('stores the file under a date-prefixed key', async function () {
    const putObject = sinon.stub().resolves({ ETag: '"abc"' });
    const uploader = proxyquire('../src/uploader', {
      './s3': { putObject },
    });

    const key = await uploader.upload('report.pdf', Buffer.from('x'), new Date('2024-03-05T00:00:00Z'));

    assert.strictEqual(key, '2024/03/05/report.pdf');
    sinon.assert.calledOnce(putObject);
    assert.strictEqual(putObject.firstCall.args[0].Key, '2024/03/05/report.pdf');
  });
});
