import { fireEvent, render, screen } from "@testing-library/react";

import { DateRangePicker } from "../DateRangePicker";

describe.skip("DateRangePicker keyboard navigation", () => {
  test("ArrowRight moves focus to the next day", () => {
    render(<DateRangePicker month={new Date(2024, 0, 1)} />);
    const jan1 = screen.getByRole("gridcell", { name: "1" });
    jan1.focus();
    fireEvent.keyDown(jan1, { key: "ArrowRight" });
    expect(screen.getByRole("gridcell", { name: "2" })).toHaveFocus();
  });

  test("Escape clears a half-selected range", () => {
    render(<DateRangePicker month={new Date(2024, 0, 1)} />);
    fireEvent.click(screen.getByRole("gridcell", { name: "10" }));
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByText(/selected/i)).toBeNull();
  });
});
