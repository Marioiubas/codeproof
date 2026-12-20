import { describe, expect, it } from "vitest";
import { registerUser } from "../src/users/register";
import { InMemoryUserRepo } from "../src/users/in-memory-repo";
import { RecordingMailer } from "./support/recording-mailer";
import { FixedClock } from "./support/fixed-clock";

describe("registerUser", () => {
  it("stores the user and sends exactly one welcome email", async () => {
    const repo = new InMemoryUserRepo();
    const mailer = new RecordingMailer();
    const clock = new FixedClock(new Date("2024-05-01T00:00:00Z"));

    const user = await registerUser({ email: "ada@example.com" }, { repo, mailer, clock });

    expect(await repo.findByEmail("ada@example.com")).toEqual(user);
    expect(user.createdAt).toEqual(new Date("2024-05-01T00:00:00Z"));
    expect(mailer.sent).toEqual([{ to: "ada@example.com", template: "welcome" }]);
  });
});
