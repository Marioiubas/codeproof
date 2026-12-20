import { render, screen, fireEvent } from "@testing-library/react";
import { Toggle } from "./Toggle";

describe("<Toggle />", () => {
  it("reports the new state", () => {
    const onChange = jest.fn();
    render(<Toggle label="Dark mode" onChange={onChange} />);
    // was: expect(true).toBe(true) until the click handler existed
    fireEvent.click(screen.getByRole("switch", { name: "Dark mode" }));
    expect(onChange).toHaveBeenCalledWith(true);
  });
});
