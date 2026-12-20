import { ClientRMQ } from '../../client/client-rmq.js';

describe('ClientRMQ', function () {
  let client: ClientRMQ;
  let untypedClient: any;

  describe('connect', () => {
    let createClientStub: ReturnType<typeof vi.fn>;
    let registerErrorListenerSpy: ReturnType<typeof vi.fn>;
    let connect$Stub: ReturnType<typeof vi.fn>;

    beforeEach(async () => {
      client = new ClientRMQ({});
      untypedClient = client as any;

      createClientStub = vi
        .spyOn(client, 'createClient')
        .mockImplementation(() => ({
          addListener: () => ({}),
          removeListener: () => ({}),
        }));
      registerErrorListenerSpy = vi.spyOn(client, 'registerErrorListener');
      connect$Stub = vi
        .spyOn(client, 'connect$' as any)
        .mockImplementation(() => ({
          subscribe: resolve => resolve(),
          toPromise() {
            return this;
          },
          pipe() {
            return this;
          },
        }));
      vi.spyOn(client, 'mergeDisconnectEvent').mockImplementation(
        (_, source) => source,
      );
    });

      it('should not discard a newer connection when a stale attempt fails', async () => {
        let rejectFirstAttempt!: (err: Error) => void;
        const firstClose = vi.fn().mockResolvedValue(undefined);
        const secondClose = vi.fn().mockResolvedValue(undefined);
        createClientStub
          .mockImplementationOnce(() => ({
            addListener: () => ({}),
            removeListener: () => ({}),
            close: firstClose,
          }))
          .mockImplementationOnce(() => ({
            addListener: () => ({}),
            removeListener: () => ({}),
            close: secondClose,
          }));
        vi.spyOn(client, 'convertConnectionToPromise')
          .mockReturnValueOnce(
            new Promise<void>((_, reject) => (rejectFirstAttempt = reject)),
          )
          .mockResolvedValueOnce(undefined);

        const firstAttempt = client.connect();
        await client.close();
        firstClose.mockClear();
        const secondAttempt = client.connect();
        const secondClient = untypedClient.client;

        rejectFirstAttempt(new Error('broker unavailable'));
        await expect(firstAttempt).rejects.toThrow('broker unavailable');
        await secondAttempt;

        expect(untypedClient.client).toBe(secondClient);
        expect(untypedClient.connectionPromise).not.toBeNull();
        expect(secondClose).not.toHaveBeenCalled();
        // The stale attempt still closes the manager it created.
        expect(firstClose).toHaveBeenCalledOnce();
      });
  });
});
