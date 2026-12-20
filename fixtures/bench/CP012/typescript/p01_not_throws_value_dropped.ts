import test from 'ava';
import {normalizeRetryMethod, normalizeRetryOptions} from '../source/utils/normalize.js';

test('retry limit validation accepts negative zero', t => {
	t.notThrows(() => normalizeRetryOptions(-0));
	t.notThrows(() => normalizeRetryOptions({limit: -0}));
});
