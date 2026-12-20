import {parseShardPair} from '../parseShardPair';

it('raises an exception if shard has wrong format', () => {
  expect(() => parseShardPair('mumble')).toThrow(
    'string in the format of <n>/<m>',
  );
});
