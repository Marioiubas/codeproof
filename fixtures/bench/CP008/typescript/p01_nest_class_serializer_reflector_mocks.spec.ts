import { of } from 'rxjs';
import { CallHandler, ExecutionContext } from '../../interfaces/index.js';
import { ClassSerializerInterceptor } from '../../serializer/class-serializer.interceptor.js';

describe('ClassSerializerInterceptor', () => {
  let interceptor: ClassSerializerInterceptor;
  let mockReflector: any;
  let mockTransformerPackage: any;

  beforeEach(() => {
    mockReflector = {
      getAllAndOverride: vi.fn(),
    };
    mockTransformerPackage = {
      classToPlain: vi.fn(),
      plainToInstance: vi.fn(),
    };
  });

  describe('intercept', () => {
    let mockExecutionContext: ExecutionContext;
    let mockCallHandler: CallHandler;

    beforeEach(() => {
      interceptor = new ClassSerializerInterceptor(mockReflector, {
        transformerPackage: mockTransformerPackage,
      });

      mockExecutionContext = {
        getHandler: vi.fn(),
        getClass: vi.fn(),
      } as any;

      mockCallHandler = {
        handle: vi.fn(),
      } as any;
    });

    it('should call reflector with handler and class', async () => {
      const response = { id: 1 };
      const mockHandler = {};
      const mockClass = {};

      (
        mockExecutionContext.getHandler as ReturnType<typeof vi.fn>
      ).mockReturnValue(mockHandler);
      (
        mockExecutionContext.getClass as ReturnType<typeof vi.fn>
      ).mockReturnValue(mockClass);
      mockReflector.getAllAndOverride.mockReturnValue(undefined);
      mockTransformerPackage.classToPlain.mockReturnValue(response);
      (mockCallHandler.handle as ReturnType<typeof vi.fn>).mockReturnValue(
        of(response),
      );

      const result$ = await interceptor.intercept(
        mockExecutionContext,
        mockCallHandler,
      );
      await new Promise<void>(resolve => {
        result$.subscribe(() => {
          expect(mockReflector.getAllAndOverride).toHaveBeenCalledOnce();
          const args = mockReflector.getAllAndOverride.mock.calls[0];
          expect(args[1]).toEqual([mockHandler, mockClass]);
          resolve();
        });
      });
    });
  });
});
