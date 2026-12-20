import test from 'ava';

import { slugify } from '../index.js';

test('slugify keeps digits and lowercases', t => {
	const result = slugify('Release 2.0 Notes');
	t.truthy(result);
	t.is(result, 'release-2-0-notes');
});
