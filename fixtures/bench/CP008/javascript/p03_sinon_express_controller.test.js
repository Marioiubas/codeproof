const sinon = require('sinon');
const { expect } = require('chai');
const controller = require('../src/controllers/invoices');
const invoices = require('../src/services/invoices');
const pdf = require('../src/services/pdf');
const storage = require('../src/services/storage');
const audit = require('../src/services/audit');

describe('POST /invoices/:id/send', () => {
  afterEach(() => sinon.restore());

  it('renders, uploads and audits the invoice', async () => {
    sinon.stub(invoices, 'findById').resolves({ id: 'inv-1', customerEmail: 'a@b.c', total: 100 });
    sinon.stub(pdf, 'render').resolves(Buffer.from('%PDF'));
    sinon.stub(storage, 'upload').resolves('https://files.example/inv-1.pdf');
    sinon.stub(invoices, 'markSent').resolves();
    const auditStub = sinon.stub(audit, 'record').resolves();
    const req = { params: { id: 'inv-1' }, user: { id: 'u-1' } };
    const res = { status: sinon.stub().returnsThis(), json: sinon.stub() };

    await controller.send(req, res);

    expect(res.status.calledWith(202)).to.equal(true);
    expect(res.json.firstCall.args[0]).to.deep.equal({ url: 'https://files.example/inv-1.pdf' });
    expect(auditStub.calledWith('u-1', 'invoice.sent', 'inv-1')).to.equal(true);
  });
});
