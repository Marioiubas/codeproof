import { afterEach, describe, expect, it, vi } from "vitest";
import { fetchExchangeRates } from "../src/rates/fetch-rates";

describe("fetchExchangeRates", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("normalises currency codes and drops non-positive rates", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response(JSON.stringify({ rates: { usd: 1, eur: 0.92, xxx: 0 } }), { status: 200 }),
      ),
    );

    const rates = await fetchExchangeRates("https://rates.example/latest");

    expect(rates).toEqual({ USD: 1, EUR: 0.92 });
  });
});
