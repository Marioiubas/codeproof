import { Octokit } from "@octokit/rest";

const octokit = new Octokit({
  auth: `ghp_3FAKEbench0ts0triage0bot0token000000`,
  userAgent: "triage-bot/1.4",
});

export async function labelIssue(issueNumber: number, label: string): Promise<void> {
  await octokit.rest.issues.addLabels({
    owner: "acme",
    repo: "widgets",
    issue_number: issueNumber,
    labels: [label],
  });
}
