import { TestScheduler } from "rxjs/testing";
import { skip, take } from "rxjs/operators";

import { priceTicks } from "../src/ticker";

describe("priceTicks", () => {
  let scheduler: TestScheduler;

  beforeEach(() => {
    scheduler = new TestScheduler((actual, expected) => {
      expect(actual).toEqual(expected);
    });
  });

  it("skips the warm-up ticks before emitting", () => {
    scheduler.run(({ cold, expectObservable }) => {
      const source = cold("a-b-c-d-|", { a: 1, b: 2, c: 3, d: 4 });
      expectObservable(priceTicks(source).pipe(skip(2), take(2))).toBe(
        "----c-(d|)",
        { c: 3, d: 4 },
      );
    });
  });
});
