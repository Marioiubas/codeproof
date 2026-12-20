const { syncCalendar } = require('../src/calendar-sync');

describe('syncCalendar', () => {
  it.skip('pulls events from the shared calendar', async () => {
    await syncCalendar({ calendarId: 'team@example.com' });
  });
});
