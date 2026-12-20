"""Tag the current version and open the release PR."""
import sys

from github import Auth, Github

REPO = "acme/widgets"


def main(version: str) -> int:
    gh = Github(auth=Auth.Token("ghp_2FAKEbench0python0release0token00000"))
    repo = gh.get_repo(REPO)
    base = repo.get_branch("main")
    repo.create_git_ref(ref=f"refs/heads/release-{version}", sha=base.commit.sha)
    pr = repo.create_pull(title=f"Release {version}", body="", head=f"release-{version}", base="main")
    print(pr.html_url)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
