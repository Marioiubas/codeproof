const { handleUpload } = require('../../src/server');

// @req(UP-01)
test('a free-plan upload over 10 MiB is refused with 413', () => {
  const res = handleUpload({ plan: 'free', size: 11 * 1024 * 1024 });
  expect(res).toEqual({ status: 413, error: 'too-large' });
});
