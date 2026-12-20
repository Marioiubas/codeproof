import { BatchSender } from '../src/telemetry/batchSender';
import { RecordingTransport } from './helpers/recordingTransport';

describe('BatchSender', () => {
  it('flushes all buffered events in one request', async () => {
    const transport = new RecordingTransport();
    const sender = new BatchSender(transport, { maxBatch: 10 });
    sender.enqueue({ name: 'a' });
    sender.enqueue({ name: 'b' });

    void sender.flush();
    await sender.idle();

    expect(transport.requests).toHaveLength(1);
    expect(transport.requests[0].events.map((e) => e.name)).toEqual(['a', 'b']);
  });
});
