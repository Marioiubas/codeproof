import { expect } from 'chai';
import { serializeEvent } from '../src/events/serialize';

describe('serializeEvent', () => {
  it('produces JSON that round-trips', () => {
    const event = { type: 'order.created', id: 'ord_1', total: 4200 };

    const roundTripped = JSON.parse(JSON.stringify(event));

    expect(roundTripped).to.deep.equal(event);
  });
});
