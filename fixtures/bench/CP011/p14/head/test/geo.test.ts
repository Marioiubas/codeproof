import { describe, expect, it } from "vitest";
import { zoneFor } from "../src/geo/zone";
import { surchargeCents } from "../src/geo/surcharge";

describe("delivery zones", () => {
  // @req(DEL-02)
  it("classifies short and medium distances", () => {
    expect(zoneFor(10)).toBe("local");
    expect(zoneFor(50)).toBe("regional");
  });

  // @req(DEL-02)
  it("charges nothing for a local parcel", () => {
    expect(surchargeCents(10, false)).toBe(0);
  });
});
