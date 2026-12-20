import test from 'ava';
import {normalizeRetryMethod, normalizeRetryOptions} from '../source/utils/normalize.js';

test('retry method normalization lowercases standard methods and preserves custom methods', t => {
	for (const [method, expected] of [
		['GET', 'get'],
		['OPTIONS', 'options'],
		['TRACE', 'trace'],
		['Purge', 'Purge'],
	]) {
		t.is(normalizeRetryMethod(method), expected);
	}

	t.deepEqual(normalizeRetryOptions({methods: ['TRACE', 'Purge'] as never}).methods, ['trace', 'Purge']);
});
