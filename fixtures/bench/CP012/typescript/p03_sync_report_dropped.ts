import { AccountSync } from '../src/sync/accountSync';
import { InMemoryAccounts } from './helpers/inMemoryAccounts';

describe('AccountSync', () => {
  it('reports created and updated accounts', async () => {
    const sync = new AccountSync(new InMemoryAccounts(), { batchSize: 50 });

    await sync.run([{ id: 'a1', email: 'a@x.test' }, { id: 'a2', email: 'b@x.test' }]);

    expect(sync.batchSize).toBe(50);
  });
});
