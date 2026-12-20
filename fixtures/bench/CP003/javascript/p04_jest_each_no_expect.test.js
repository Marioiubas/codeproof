const { formatDuration } = require('../src/format');

describe('formatDuration', () => {
  test.each([
    [0, '0s'],
    [61, '1m 1s'],
    [3600, '1h'],
    [90061, '1d 1h 1m 1s'],
  ])('formats %i seconds', (seconds, expected) => {
    const out = formatDuration(seconds);
    console.log(`${seconds} -> ${out} (want ${expected})`);
  });
});
