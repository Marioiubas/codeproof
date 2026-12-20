const assert = require('node:assert');

const { parseCron } = require('../lib/cron');

describe('parseCron', function () {
  context('with step values', function () {
    it('expands */15 in the minute field', function () {
      assert.deepStrictEqual(parseCron('*/15 * * * *').minutes, [0, 15, 30, 45]);
    });
  });

  context.only('with day-of-week names', function () {
    it('maps MON-FRI to 1..5', function () {
      assert.deepStrictEqual(parseCron('0 9 * * MON-FRI').daysOfWeek, [1, 2, 3, 4, 5]);
    });

    it('rejects an unknown day name', function () {
      assert.throws(() => parseCron('0 9 * * FUNDAY'), /unknown day name/);
    });
  });

  context('with ranges', function () {
    it('expands 1-3 in the hour field', function () {
      assert.deepStrictEqual(parseCron('0 1-3 * * *').hours, [1, 2, 3]);
    });
  });
});
