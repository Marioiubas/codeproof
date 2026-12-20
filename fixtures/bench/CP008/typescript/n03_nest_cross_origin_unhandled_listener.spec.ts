import { Logger } from '@nestjs/common';
import { CrossOriginProtection } from '../../security/cross-origin-protection.js';
import { NoopHttpAdapter } from '../utils/noop-adapter.js';

describe('CrossOriginProtection', () => {
  class TestAdapter extends NoopHttpAdapter {
    getRequestMethod(request: any) {
      return request.method;
    }
    getRequestUrl(request: any) {
      return request.url;
    }
  }
  const adapter = new TestAdapter({});
  const crossSitePost = (url: string, method = 'POST') => ({
    method,
    url,
    headers: {
      host: 'app.example',
      origin: 'https://evil.example',
      'sec-fetch-site': 'cross-site',
    },
  });

  describe('exclude', () => {
    const isExcluded = (
      protection: CrossOriginProtection,
      url: string,
      method = 'POST',
    ) => protection.check(crossSitePost(url, method)) === undefined;

    describe('when the predicate returns something other than a boolean', () => {
      let warn: ReturnType<typeof vi.spyOn>;

      beforeEach(() => {
        warn = vi.spyOn(Logger.prototype, 'warn').mockImplementation(() => {});
      });

      afterEach(() => {
        warn.mockRestore();
      });

      it('handles the rejection of a promise it returns', async () => {
        const unhandled = vi.fn();
        process.on('unhandledRejection', unhandled);
        try {
          const protection = new CrossOriginProtection(adapter, {
            exclude: (() => Promise.reject(new Error('lookup failed'))) as any,
          });
          expect(isExcluded(protection, '/public/form')).toBe(false);
          await new Promise(resolve => setImmediate(resolve));
          expect(unhandled).not.toHaveBeenCalled();
        } finally {
          process.off('unhandledRejection', unhandled);
        }
      });
    });
  });
});
