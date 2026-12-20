import { describe, test, expect, vi, afterEach } from 'vitest';

    describe('when score-api is sending a JSON-RPC error', () => {
      test('rejects with the JSON-RPC error object', () => {
        const result = { error: { message: 'Oh no' } };
        fetch.mockReturnValue({
          text: () => new Promise((resolve) => resolve(JSON.stringify(result)))
        });

        expect(_validate({})).rejects.toEqual(result.error);
      });
    });
