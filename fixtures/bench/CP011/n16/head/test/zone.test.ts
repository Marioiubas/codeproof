import { describe, expect, it } from "vitest";
import { zoneFor } from "../src/geo/zone";
import { km } from "./helpers/distances";

describe("zoneFor", () => {
  // @req(DEL-01)
  it.each([
    [km(15), "local"],
    [km(16), "regional"],
    [km(120), "regional"],
    [km(121), "national"],
  ])("%s km is %s", (distance, zone) => {
    expect(zoneFor(distance)).toBe(zone);
  });
});
