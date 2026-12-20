import { objectToMap } from './utils/object-to-map.js';

describe('ServerNats', () => {
  let server: ServerNats;
  let untypedServer: any;

  beforeEach(async () => {
    server = new ServerNats({});
    untypedServer = server as any;

    // Eagerly init serializer/deserializer (loadPackage is async in ESM)
    if (typeof untypedServer.serializer?.init === 'function') {
      await untypedServer.serializer.init();
    }
    if (typeof untypedServer.deserializer?.init === 'function') {
      await untypedServer.deserializer.init();
    }
  });
  describe('listen', () => {
    let client: any;
    let callbackSpy: ReturnType<typeof vi.fn>;

    beforeEach(() => {
      client = {
        status: vi.fn().mockReturnValue({
          async *[Symbol.asyncIterator]() {},
        }),
      };
      vi.spyOn(server, 'createNatsClient').mockResolvedValue(client);
      callbackSpy = vi.fn();
    });

    it('should close the created client and skip startup when closed before createNatsClient resolves', async () => {
      let resolveClient!: (value: any) => void;
      const pendingClient = {
        close: vi.fn().mockResolvedValue(undefined),
        status: vi.fn().mockReturnValue({
          async *[Symbol.asyncIterator]() {},
        }),
      };
      vi.spyOn(server, 'createNatsClient').mockImplementation(
        () =>
          new Promise(resolve => {
            resolveClient = resolve;
          }),
      );
      const startSpy = vi.spyOn(server, 'start').mockImplementation(() => {});

      const listenPromise = server.listen(callbackSpy as any);
      await server.close();
      resolveClient(pendingClient);
      await listenPromise;

      expect(pendingClient.close).toHaveBeenCalledOnce();
      expect(startSpy).not.toHaveBeenCalled();
      expect(untypedServer.natsClient).toBeUndefined();
      expect(callbackSpy).toHaveBeenCalledWith(expect.any(Error));
    });
  });
});
