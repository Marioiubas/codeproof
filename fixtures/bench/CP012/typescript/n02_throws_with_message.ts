import test from 'ava';
import {normalizeRetryMethod, normalizeRetryOptions} from '../source/utils/normalize.js';

test('retry validation preserves error messages and precedence', t => {
	t.throws(() => normalizeRetryOptions({limit: -1, methods: false} as never), {
		name: 'TypeError',
		message: '`retry.limit` must be a finite, non-negative integer',
	});

	for (const key of ['methods', 'statusCodes', 'afterStatusCodes']) {
		t.throws(() => normalizeRetryOptions({[key]: false} as never), {
			name: 'Error',
			message: `retry.${key} must be an array`,
		});
	}
});
