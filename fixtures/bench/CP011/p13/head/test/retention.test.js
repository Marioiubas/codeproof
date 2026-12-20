const { retentionDays } = require('../src/retention');

// @req(RET-01)
test('each plan has its retention window', () => {
  expect(retentionDays('free')).toBe(7);
  expect(retentionDays('team')).toBe(90);
  expect(retentionDays('enterprise')).toBe(365);
});
