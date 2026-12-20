import { render, screen } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { setupServer } from "msw/node";
import { OrderHistory } from "../OrderHistory";

const server = setupServer(
  http.get("/api/orders", () =>
    HttpResponse.json([
      { id: "o-1", total: 1250, status: "shipped" },
      { id: "o-2", total: 990, status: "refunded" },
    ]),
  ),
);

beforeAll(() => server.listen());
afterAll(() => server.close());

it("lists orders with formatted totals and a refunded badge", async () => {
  render(<OrderHistory />);

  expect(await screen.findByTestId("order-o-1")).toHaveTextContent("$12.50 shipped");
  expect(screen.getByTestId("order-o-2")).toHaveTextContent("$9.90 refunded");
});
