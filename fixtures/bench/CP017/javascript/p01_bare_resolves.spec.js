import { describe, test, expect, vi, afterEach } from 'vitest';

      test('send a JSON-RPC payload to score-api', async () => {
        const result = { result: 'OK' };
        fetch.mockReturnValue({
          text: () => new Promise((resolve) => resolve(JSON.stringify(result)))
        });

        expect(_validate({})).resolves;
        expect(fetch).toHaveBeenCalledWith(
          'https://score.snapshot.org/',
          expect.objectContaining({
            body: JSON.stringify({
              jsonrpc: '2.0',
              method: 'validate',
              params: payload
            })
          })
        );
      });
