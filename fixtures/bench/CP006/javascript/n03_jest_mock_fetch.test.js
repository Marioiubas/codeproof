const { loadProfile } = require("../src/profile");

const mockFetch = jest.fn();
global.fetch = mockFetch;

describe("loadProfile", () => {
  afterEach(() => mockFetch.mockReset());

  it("returns the display name from the API", async () => {
    mockFetch.mockResolvedValue({ ok: true, json: async () => ({ name: "Ada" }) });
    await expect(loadProfile(7)).resolves.toEqual({ id: 7, name: "Ada" });
    expect(mockFetch).toHaveBeenCalledWith("/api/users/7");
  });
});
