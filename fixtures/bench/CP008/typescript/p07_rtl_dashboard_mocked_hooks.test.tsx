import { render, screen } from "@testing-library/react";
import { Dashboard } from "../Dashboard";
import { useRouter } from "next/router";
import { useSession } from "../../hooks/useSession";
import { useProjects } from "../../hooks/useProjects";
import { useFeatureFlag } from "../../hooks/useFeatureFlag";
import { useBilling } from "../../hooks/useBilling";

jest.mock("next/router", () => ({ useRouter: jest.fn() }));
jest.mock("../../hooks/useSession");
jest.mock("../../hooks/useProjects");
jest.mock("../../hooks/useFeatureFlag");
jest.mock("../../hooks/useBilling");

it("shows the upgrade banner for free-plan owners", () => {
  (useRouter as jest.Mock).mockReturnValue({ query: {}, push: jest.fn() });
  (useSession as jest.Mock).mockReturnValue({ user: { name: "Ada", role: "owner" } });
  (useProjects as jest.Mock).mockReturnValue({ data: [], isLoading: false });
  (useFeatureFlag as jest.Mock).mockReturnValue(true);
  (useBilling as jest.Mock).mockReturnValue({ plan: "free" });

  render(<Dashboard />);

  expect(screen.getByRole("banner", { name: /upgrade/i })).toHaveTextContent("Ada, upgrade to Pro");
});
