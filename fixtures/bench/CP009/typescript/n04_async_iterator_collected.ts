import { paginate } from '../src/api/paginate';
import { FakeClient } from './helpers/fakeClient';

describe('paginate', () => {
  it('follows next cursors until exhausted', async () => {
    const client = new FakeClient([['a', 'b'], ['c']]);
    const ids: string[] = [];

    for await (const page of paginate(client, { pageSize: 2 })) {
      ids.push(...page.items.map((i) => i.id));
    }

    expect(ids).toEqual(['a', 'b', 'c']);
  });
});
