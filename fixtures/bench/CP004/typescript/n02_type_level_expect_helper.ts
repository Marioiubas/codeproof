import type {
  DatafileContent,
  ObjectValue,
  VariableValue,
  VariationValue,
} from "@featurevisor/types";

import { createFeaturevisor } from "./instance";
import type { FeaturevisorModule } from "./modules";

type IsAny<T> = 0 extends 1 & T ? true : false;
type IsExact<TActual, TExpected> =
  IsAny<TActual> extends true
    ? IsAny<TExpected>
    : IsAny<TExpected> extends true
      ? false
      : [TActual] extends [TExpected]
        ? [TExpected] extends [TActual]
          ? true
          : false
        : false;

function expectExactType<T extends true>(value: T): void {
  expect(value).toBe(true);
}

describe("sdk: instance", function () {
  it("should support optional generic variation and variable result types", function () {
    interface CheckoutConfig {
      title: string;
      maxItems: number;
    }

    const f = createFeaturevisor({});

    const variation = f.getVariation("checkout", {}, { defaultVariationValue: "control" });
    const typedVariation = f.getVariation<"control" | "treatment">(
      "checkout",
      {},
      {
        defaultVariationValue: "control",
      },
    );
    const variable = f.getVariable(
      "checkout",
      "config",
      {},
      {
        defaultVariableValue: { title: "Checkout", maxItems: 5 },
      },
    );
    const typedVariable = f.getVariable<CheckoutConfig>(
      "checkout",
      "config",
      {},
      {
        defaultVariableValue: { title: "Checkout", maxItems: 5 },
      },
    );

    expectExactType<IsExact<typeof variation, VariationValue | null>>(true);
    expectExactType<IsExact<typeof typedVariation, "control" | "treatment" | null>>(true);
    expectExactType<IsExact<typeof variable, VariableValue | null>>(true);
    expectExactType<IsExact<typeof typedVariable, CheckoutConfig | null>>(true);

    expect(variation).toBe("control");
    expect(typedVariation).toBe("control");
    expect(variable).toEqual({ title: "Checkout", maxItems: 5 });
    expect(typedVariable).toEqual({ title: "Checkout", maxItems: 5 });
  });
});
