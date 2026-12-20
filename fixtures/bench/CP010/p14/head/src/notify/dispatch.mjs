export async function dispatch(message, hour, transport) {
  if (message.respectQuietHours) {
    const { shouldDeliver } = await import('./quietHours.mjs');
    if (!shouldDeliver(message, hour)) {
      return 'deferred';
    }
  }
  await transport.send(message);
  return 'sent';
}
