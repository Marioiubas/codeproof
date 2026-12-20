import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { debounce } from "../src/util/debounce";

describe("debounce", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("collapses a burst of calls into one trailing call with the last arguments", () => {
    const seen: string[] = [];
    const save = debounce((value: string) => seen.push(value), 200);

    save("a");
    vi.advanceTimersByTime(100);
    save("ab");
    vi.advanceTimersByTime(100);
    save("abc");
    vi.advanceTimersByTime(199);
    expect(seen).toEqual([]);

    vi.advanceTimersByTime(1);
    expect(seen).toEqual(["abc"]);
  });
});
