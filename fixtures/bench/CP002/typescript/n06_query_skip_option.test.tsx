import { MockedProvider } from "@apollo/client/testing";
import { render, screen } from "@testing-library/react";

import { USER_QUERY, UserBadge } from "./UserBadge";

const mocks = [
  {
    request: { query: USER_QUERY, variables: { id: "u1" } },
    result: { data: { user: { id: "u1", name: "Ada" } } },
  },
];

it("does not fetch while skip is true", () => {
  render(
    <MockedProvider mocks={mocks}>
      <UserBadge id="u1" skip />
    </MockedProvider>,
  );
  expect(screen.getByText("Not loaded")).toBeInTheDocument();
});

it("fetches once skip becomes false", async () => {
  render(
    <MockedProvider mocks={mocks}>
      <UserBadge id="u1" skip={false} />
    </MockedProvider>,
  );
  expect(await screen.findByText("Ada")).toBeInTheDocument();
});
