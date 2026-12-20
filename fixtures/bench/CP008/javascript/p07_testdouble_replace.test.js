const td = require('testdouble');
const assert = require('assert');

describe('importCsv', () => {
  afterEach(() => td.reset());

  it('creates one contact per valid row', async () => {
    const parser = td.replace('../lib/csv-parser');
    const validator = td.replace('../lib/validator');
    const contacts = td.replace('../lib/contacts-repo');
    const progress = td.replace('../lib/progress');
    const { importCsv } = require('../lib/import-csv');

    td.when(parser.parse('file.csv')).thenResolve([{ email: 'a@x.io' }, { email: 'bad' }]);
    td.when(validator.isValid({ email: 'a@x.io' })).thenReturn(true);
    td.when(validator.isValid({ email: 'bad' })).thenReturn(false);
    td.when(contacts.create(td.matchers.anything())).thenResolve({ id: 1 });

    const summary = await importCsv('file.csv');

    assert.deepStrictEqual(summary, { created: 1, skipped: 1 });
    td.verify(progress.report(2, 2));
  });
});
