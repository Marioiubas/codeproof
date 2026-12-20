import { expect } from "chai";
import sinon from "sinon";
import { SyncService } from "../src/sync-service";

describe("SyncService.run", () => {
  afterEach(() => sinon.restore());

  it("pushes local changes and records the cursor", async () => {
    const api = { pull: sinon.stub().resolves([]), push: sinon.stub().resolves({ accepted: 3 }) };
    const store = {
      pending: sinon.stub().returns([{ id: 1 }, { id: 2 }, { id: 3 }]),
      markSynced: sinon.stub(),
      saveCursor: sinon.stub(),
    };
    const lock = { acquire: sinon.stub().resolves(true), release: sinon.stub().resolves() };
    const clock = { now: sinon.stub().returns(1_700_000_000_000) };
    const metrics = { increment: sinon.stub() };

    const service = new SyncService(api, store, lock, clock, metrics);
    await service.run();

    expect(api.push.calledOnceWith([{ id: 1 }, { id: 2 }, { id: 3 }])).to.equal(true);
    expect(store.saveCursor.calledWith(1_700_000_000_000)).to.equal(true);
    expect(lock.release.calledOnce).to.equal(true);
  });
});
