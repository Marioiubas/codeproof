'use strict';

let createRuntime;

const moduleNameMapper = {
  'module/name/(.*)': '<rootDir>/mapped_module_$1.js',
};

describe('Runtime', () => {
  beforeEach(() => {
    createRuntime = require('createRuntime');
  });

  describe('createMockFromModule', () => {
    it('resolves mapped modules correctly', async () => {
      const runtime = await createRuntime(__filename, {moduleNameMapper});
      const root = runtime.requireModule(runtime.__mockRootPath);
      const mockModule = root.jest.createMockFromModule(
        'module/name/createMockFromModule',
      );

      expect(mockModule.test.mock).toBeTruthy();
    });
  });
});
