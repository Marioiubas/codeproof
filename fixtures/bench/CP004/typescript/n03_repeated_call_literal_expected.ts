import { createFeaturevisor } from "./instance";

describe("sdk: instance", function () {

  it("returns acceptance independently of whether content changed", () => {
    const sdk = createFeaturevisor({ onDiagnostic: () => {} });
    const datafile = createTestDatafile();
    const accepted: boolean = sdk.setDatafile(datafile);
    expect(accepted).toBe(true);
    expect(sdk.setDatafile(datafile)).toBe(true);
    expect(sdk.setDatafile(JSON.stringify(datafile), true)).toBe(true);
    sdk.on("datafile_set", () => {
      throw new Error("application callback");
    });
    expect(sdk.setDatafile(datafile, true)).toBe(true);
    sdk.close();
    expect(sdk.setDatafile(datafile)).toBe(false);
  });
});
