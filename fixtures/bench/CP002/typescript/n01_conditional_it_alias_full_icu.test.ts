import { describe, expect, it } from "vitest";
import { intlFormat } from "./index.ts";

// Before Node version 13.0.0, only the locale data for en-US is available by default.
const hasFullICU = () => {
  try {
    const january = new Date(9e8);
    const spanish = new Intl.DateTimeFormat("es", { month: "long" });
    return spanish.format(january) === "enero";
  } catch (_err) {
    return false;
  }
};

const fullICUOnly = hasFullICU() ? it : it.skip;

const getOperationSystemLocale = () => {
  // https://stackoverflow.com/questions/46072248/node-js-how-to-detect-user-language/46072415
  return Intl.DateTimeFormat().resolvedOptions().locale;
};

describe("intlFormat", () => {
  describe("formats date", () => {
    fullICUOnly(
      "should work without format's options and locale's options",
      () => {
        const date = new Date(2019, 9 /* Oct */, 4, 12, 30, 13, 456);
        const result = intlFormat(date);
        const localeResult = intlFormat(date, {
          locale: getOperationSystemLocale(),
        });

        expect(result).toBe(localeResult);
      },
    );
  });
});
