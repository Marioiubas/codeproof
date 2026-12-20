import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { CheckoutButton } from "./CheckoutButton";

describe("<CheckoutButton />", () => {
  it("renders the total", () => {
    render(<CheckoutButton totalCents={1999} onCheckout={() => {}} />);
    expect(screen.getByRole("button")).toHaveTextContent("Pay $19.99");
  });

  it.skip("is disabled while the payment is pending", async () => {
    const user = userEvent.setup();
    render(<CheckoutButton totalCents={1999} onCheckout={() => new Promise(() => {})} />);
    await user.click(screen.getByRole("button"));
    expect(screen.getByRole("button")).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent("Processing");
  });
});
