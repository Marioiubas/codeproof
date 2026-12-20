import test from 'ava';
import ky, {replaceOption, type Hooks} from '../source/index.js';
import {validateAndMerge} from '../source/utils/merge.js';

test('hooks cleared between merge sources do not return in a later source', t => {
	const parentHook = () => undefined;
	const childHook = () => undefined;
	const options = validateAndMerge(
		{hooks: {beforeRequest: [parentHook]}},
		{hooks: undefined},
		{hooks: {beforeRequest: [childHook]}},
	);

	t.deepEqual(options.hooks?.beforeRequest, [childHook]);
});

