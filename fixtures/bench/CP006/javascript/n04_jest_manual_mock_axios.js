// Jest manual mock: picked up automatically by jest.mock("axios") in specs.
const mockAxios = {
  get: jest.fn(() => Promise.resolve({ data: {} })),
  post: jest.fn(() => Promise.resolve({ data: {} })),
  create() {
    return mockAxios;
  },
};

module.exports = mockAxios;
