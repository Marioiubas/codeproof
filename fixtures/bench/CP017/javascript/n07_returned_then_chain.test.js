const { migrate, loadSchema } = require('../src/db');

describe('loadSchema', () => {
  it('rejects once the schema table is dropped', () => {
    return migrate({ to: 0 }).then(() =>
      expect(loadSchema()).rejects.toThrow('no such table: schema'),
    );
  });
});
