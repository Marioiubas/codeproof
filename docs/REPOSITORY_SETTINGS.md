# Repository settings (maintainers)

These settings live in GitHub and crates.io, not in the repository, so CI cannot enforce them. Check them after creating a fork that publishes releases.

## Branch protection on `main`

Settings → Rules → Rulesets → New branch ruleset, target `main`:

- Require a pull request before merging (1 approval once there is a second maintainer).
- Require status checks to pass, and require branches to be up to date. Required checks:
  - `verify (ubuntu-latest)`, `verify (macos-latest)`
  - `live container isolation`
  - `first-party GitHub Action`
  - `dependencies (cargo-deny)`
  - `MSRV (rust-version in Cargo.toml)`
  - `secrets & scripts`
- Block force pushes and deletions.

## Tag protection

Add a tag ruleset for `v*` that restricts creation and deletion to maintainers, so only a maintainer can trigger `release.yml`.

## Release environment

`release.yml` publishes from the `release` environment. Settings → Environments → `release`:

- Required reviewers: at least one maintainer.
- Deployment tags: `v*` only.

## crates.io Trusted Publishing

`cargo publish` is currently run by hand from the release tag. To move it into CI without storing an API token:

1. On crates.io, open the `codeproof` crate → Settings → Trusted Publishing → Add: repository `Marioiubas/codeproof`, workflow `release.yml`, environment `release`.
2. Add a job to `release.yml` that needs `publish-release`, runs in the `release` environment with `id-token: write`, exchanges the OIDC token with `rust-lang/crates-io-auth-action` (pin it to a SHA), and runs `cargo publish --locked` with that token.
3. Revoke any long-lived crates.io token afterwards.

## Code scanning

CI uploads CodeProof's own SARIF (`category: codeproof-self`). Settings → Code security → enable code scanning alerts so the results appear under Security → Code scanning.

## Dependabot

`.github/dependabot.yml` opens weekly grouped updates for Cargo and GitHub Actions. Actions are pinned to commit SHAs with a version comment, which Dependabot keeps up to date. Enable Dependabot security updates under Settings → Code security.
