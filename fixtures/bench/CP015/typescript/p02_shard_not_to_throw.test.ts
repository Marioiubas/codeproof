import {parseShardPair} from '../parseShardPair';

it('allows valid shard format', () => {
  expect(() => parseShardPair('1/2')).not.toThrow();
});
