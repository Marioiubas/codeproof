import { ExecutionContextHost } from '@nestjs/core/helpers/execution-context-host.js';
import { WsException } from '../../errors/ws-exception.js';
import { WsExceptionsHandler } from '../../exceptions/ws-exceptions-handler.js';

describe('WsExceptionsHandler', () => {
  let handler: WsExceptionsHandler;
  let emitStub: ReturnType<typeof vi.fn>;
  let client: {
    emit: ReturnType<typeof vi.fn>;
  };
  let pattern: string;
  let data: unknown;
  let executionContextHost: ExecutionContextHost;

  beforeEach(() => {
    handler = new WsExceptionsHandler();
    emitStub = vi.fn();
    client = {
      emit: emitStub,
    };
    pattern = 'test';
    data = { foo: 'bar' };
    executionContextHost = new ExecutionContextHost([client, data, pattern]);

    client.emit.mockReturnValue(client);
  });

  describe('handle', () => {
    describe('when "includeCause" is set to true (default)', () => {
      describe('when exception is instance of WsException', () => {
        it('should emit the unknown error payload and log the error when it holds an error', () => {
          const loggerErrorSpy = vi
            .spyOn((WsExceptionsHandler as any).logger, 'error')
            .mockImplementation(() => undefined);
          const error = Object.assign(new Error('Request failed'), {
            config: { headers: { Authorization: 'Bearer secret' } },
          });

          handler.handle(new WsException(error), executionContextHost);
          expect(emitStub).toHaveBeenCalledWith('exception', {
            status: 'error',
            message: 'Internal server error',
            cause: {
              pattern,
              data,
            },
          });
          expect(loggerErrorSpy).toHaveBeenCalledWith(error);
          loggerErrorSpy.mockRestore();
        });
      });
    });
  });
});
