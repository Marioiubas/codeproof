import { dispatch } from '../src/notify/dispatch.mjs';

// @req(NOTIF-02)
test('sends immediately when quiet hours are not requested', async () => {
  const sent = [];
  const transport = { send: async (m) => sent.push(m.id) };
  const result = await dispatch({ id: 'n1', respectQuietHours: false }, 23, transport);
  expect(result).toBe('sent');
  expect(sent).toEqual(['n1']);
});
