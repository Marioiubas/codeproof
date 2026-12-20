import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { UTCDate } from "./index.js";

  describe("getHours", () => {
    it("returns UTC hours", () => {
      expect(new UTCDate(1987, 1, 11, 3).getHours()).toBe(3);
    });
  });

  describe("getMilliseconds()", () => {
    it.todo("returns UTC milliseconds");
  });

  describe("getMinutes()", () => {
    it("returns UTC minutes", () => {
      expect(new UTCDate(1987, 1, 11, 3, 30).getMinutes()).toBe(30);
    });
  });

  describe("getMonth", () => {
    it("returns UTC month", () => {
      expect(new UTCDate(1999, 11, 31, 23).getMonth()).toBe(11);
    });
  });

  describe("getSeconds", () => {
    it.todo("returns UTC seconds");
  });
