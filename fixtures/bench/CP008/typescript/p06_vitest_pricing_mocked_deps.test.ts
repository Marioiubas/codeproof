import { describe, expect, it, vi } from "vitest";
import { quote } from "../src/pricing/quote";
import { getRates } from "../src/pricing/rates";
import { findCustomer } from "../src/customers/repo";
import { now } from "../src/clock";
import { cache } from "../src/cache";

vi.mock("../src/pricing/rates");
vi.mock("../src/customers/repo");
vi.mock("../src/clock");
vi.mock("../src/cache", () => ({ cache: { get: vi.fn(), set: vi.fn() } }));

describe("quote", () => {
  it("applies the loyalty discount for long-standing customers", async () => {
    vi.mocked(getRates).mockResolvedValue({ base: 100, loyaltyDiscount: 0.1 });
    vi.mocked(findCustomer).mockResolvedValue({ id: "c-7", since: new Date("2019-01-01") });
    vi.mocked(now).mockReturnValue(new Date("2024-01-01"));
    vi.mocked(cache.get).mockReturnValue(undefined);

    const result = await quote("c-7", "plan-pro");

    expect(result.total).toBe(90);
    expect(cache.set).toHaveBeenCalledWith("quote:c-7:plan-pro", result);
  });
});
