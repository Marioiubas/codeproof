import { of } from 'rxjs';
import { AbstractHttpAdapter } from '../../adapters/index.js';
import { ApplicationConfig } from '../../application-config.js';
import { GuardsConsumer } from '../../guards/guards-consumer.js';
import { GuardsContextCreator } from '../../guards/guards-context-creator.js';
import { NestContainer } from '../../injector/container.js';
import { InterceptorsConsumer } from '../../interceptors/interceptors-consumer.js';
import { InterceptorsContextCreator } from '../../interceptors/interceptors-context-creator.js';
import { PipesConsumer } from '../../pipes/pipes-consumer.js';
import { PipesContextCreator } from '../../pipes/pipes-context-creator.js';
import { RouteParamsFactory } from '../../router/route-params-factory.js';
import { RouterExecutionContext } from '../../router/router-execution-context.js';
import { NoopHttpAdapter } from '../utils/noop-adapter.js';

describe('RouterExecutionContext', () => {
  let contextCreator: RouterExecutionContext;
  let callback: any;
  let applySpy: ReturnType<typeof vi.fn>;
  let factory: RouteParamsFactory;
  let consumer: PipesConsumer;
  let guardsConsumer: GuardsConsumer;
  let interceptorsConsumer: InterceptorsConsumer;
  let adapter: AbstractHttpAdapter;

  beforeEach(() => {
    callback = {
      bind: () => ({}),
      apply: () => ({}),
    };
    applySpy = vi.spyOn(callback, 'apply');

    factory = new RouteParamsFactory();
    consumer = new PipesConsumer();
    guardsConsumer = new GuardsConsumer();
    interceptorsConsumer = new InterceptorsConsumer();
    adapter = new NoopHttpAdapter({});
    contextCreator = new RouterExecutionContext(
      factory,
      new PipesContextCreator(new NestContainer(), new ApplicationConfig()),
      consumer,
      new GuardsContextCreator(new NestContainer()),
      guardsConsumer,
      new InterceptorsContextCreator(new NestContainer()),
      interceptorsConsumer,
      adapter,
    );
  });
  describe('create', () => {
    it('should pass an unresolved Promise<Observable> to the SSE response handler', async () => {
      const result = Promise.resolve(of('test'));
      const fnHandleResponse = vi.fn().mockResolvedValue(undefined);

      vi.spyOn(contextCreator, 'getMetadata').mockReturnValue({
        argsLength: 0,
        fnHandleResponse,
        isSseHandler: true,
        paramtypes: [],
        getParamsMetadata: vi.fn().mockReturnValue([]),
        httpStatusCode: 200,
        hasCustomHeaders: false,
        responseHeaders: [],
      } as any);
      vi.spyOn(contextCreator, 'createGuardsFn').mockReturnValue(null as any);
      vi.spyOn(contextCreator, 'createPipesFn').mockReturnValue(null as any);
      vi.spyOn(interceptorsConsumer, 'intercept').mockReturnValue(
        result as any,
      );

      const proxy = contextCreator.create({} as any, callback, '', '', 0);
      await proxy({}, {}, vi.fn());

      expect(fnHandleResponse).toHaveBeenCalledOnce();
      expect(fnHandleResponse.mock.calls[0][0]).toBe(result);
    });
  });
});
