# Evidence integrity

What each digest and signature in CodeProof covers, what it does not, and how a gate uses them (v0.23).

A digest shows that bytes did not change after it was taken. A signature shows *who* took it. Neither shows that the evidence is true: a signed report of a test run is still only as good as the run. CodeProof never treats a digest as proof of correctness.

## Verification reports (`.codeproof/report.json`)

| Field | Covers | Does not cover |
|---|---|---|
| `proof_hash` | The whole report with `proof_hash` and `signature` cleared. | Anything outside the report. It is unkeyed: anyone who edits the report can recompute it. |
| `signature` (`verify --sign-key`) | `proof_hash`, signed with Ed25519. | The key's owner: a key id identifies a key, not a person. |
| `source_tree_hash` | Every *scanned* source file (every supported language: Python, JavaScript, TypeScript, TSX, Rust, Go, Java, Kotlin, C# and Ruby, minus excludes). | Test data, fixtures, shell drivers, build configuration, files in other languages. |
| `manifest.config_digest` | The active `codeproof.toml`. | |
| `manifest.dependency_digest` | Fourteen manifest and lock file names at the root. | Nested workspaces, `.cargo/config.toml`, tool configs. |
| `manifest.input_tree_digest` | Every file under the root that git tracks or does not ignore, whatever its name (names that are not UTF-8 since 1.0.0-rc.4), taken before the tests run. `.git/` and `.codeproof/` are skipped, and so are directories of the default excludes (`target/`, `build/`, `node_modules/`, …) except for the files git tracks there. | Ignored files, files outside the root, the network, the environment, permissions (a changed executable bit does not change this digest; git sees it, so the file is among `manifest.uncommitted`). Source files that git ignores one by one (`*_pb2.py`, a local `extra.py`), or that it does not track and an exclude pattern names (`build/lib.py`), and that were there when the tests ran are named among the limitations of the report (1.0.0-rc.14): the commit does not have them, so the tests can fail in a clean checkout. A directory that git ignores as a whole is not looked into, and ignored files of other kinds (data, `.env`) are not named. |

Of a symbolic link, `input_tree_digest` covers where it points, not what is there: a target outside the root can change without a mismatch.

`check-proof` compares each digest with the live tree and labels them by coverage. "Source Tree Fresh" covers scanned source only; "Input Tree Fresh" covers everything else the tests could read, and a mismatch there makes `check-proof` exit 1.

## Acceptance reports

An acceptance report (`schema_version` 1.1; 1.0 before 1.0.0-rc.6) carries no integrity by default: anything could have written it. `codeproof seal <report> [--sign-key <key>]` adds a `seal`:

- `seal.digest`: SHA-256 of the report serialised with `seal` removed;
- `seal.signature` (optional): Ed25519 over the digest.

`seal` may add a signature to a report that is sealed, or sign it anew. It refuses one whose seal does not hold (1.0.0-rc.7): a new seal would hide that the report was changed. Remove `seal` from the file to seal it on purpose.

### Fields the format does not define (1.0.0-rc.4)

A digest is computed from the fields this release knows. A field added by hand (`"approved_by": "CISO"`) was dropped on reading, so digest and signature still held, although a person or another tool reading the file saw it. Such a file is now refused, by the path of the field:

- a verification report with a `proof_hash` and a sealed acceptance report are graded `broken`, and `check-proof` says the digest does not hold;
- a decision record or an approval is not read at all.

An acceptance report without a seal promises nothing about its fields, and may have others. Attestations and log entries always refused them.

## How a gate grades evidence

Every report the gate loads gets one integrity grade, recorded in the decision's `evidence` list and printed as `evidence: <path> [grade]`:

| Grade | Meaning | Effect |
|---|---|---|
| `signed` | The seal holds and its signature verifies against `--evidence-key`. | None. |
| `sealed` | The seal holds; no signature was checked, or it did not verify against the key. | A warning-free pass, unless the policy requires signed evidence. |
| `unverified` | No seal (an unsealed acceptance report, or a verification report without `proof_hash`). | A warning. |
| `broken` | The seal does not match the content: the report was edited after it was sealed. Also stale evidence (below): its note starts with `stale:`. | Every passing or informational check becomes inconclusive with an `integrity:` reason. Failing checks stay failing. |

A policy with `require_signed_evidence = true` (in `[policy]`) blocks unless every report is `signed`. Pass the CI key's public half with `gate --evidence-key ci.pub.pem` (or `evidence_key` in the API's `gate` params). The key is what a signature is checked against; it does not by itself make signatures mandatory: a report signed by another key, or not signed, is graded `sealed`, and only `require_signed_evidence` or strict acceptance (below) turns that into a block.

When the gate has checked a signature, the decision records the key that the report names (`key_id`) and whether the signature is one of that key (`key_verified`, 1.0.0-rc.7). A name alone proves nothing, so `check-decision --keyring`, `--revoked` and `--log` refuse a decision with evidence whose named key did not verify.

### Strict acceptance (1.0.0-rc.3)

By default the gate only warns when it was not given the means to protect itself. Strict acceptance turns each of those warnings into a block:

| Missing | Default | Strict |
|---|---|---|
| A pinned policy digest (`--policy-digest`) | warning | block |
| The changed paths (`--diff` or `--changed-files`) | warning | block |
| A signature by `--evidence-key` on every report | warning, or none for a sealed report | block |
| A way to compare a report about code with the gated commit (below) | warning (since 1.0.0-rc.11; before, it counted without comment) | unresolved: the policy's `on_inconclusive` decides |
| The symbolic links of the repository, where `[protect]` has paths (1.0.0-rc.11, [below](#links)) | warning | unresolved: the policy's `on_inconclusive` decides. Where there is no checkout at all, a warning |
| A current report, not a stale one (above) | inconclusive | block, as with `require_signed_evidence` |
| An interval with a confidence of 80% or more, or a rule about it that sets `min_confidence` (1.0.0-rc.9) | warning | unresolved: the policy's `on_inconclusive` decides |
| Requirements whose mapped tests were seen to run (evidence level `tested`), or a rule about them that sets `min_level` (1.0.0-rc.11, [below](#requirements-that-count)) | counts without comment | unresolved: the policy's `on_inconclusive` decides |
| A version 2 approval, where one is needed | version 1 if the policy accepts it | version 2 only |

Switch it on in either place:

```toml
[policy]
name = "release"
schema_version = "2"   # required with `strict`, so an older CodeProof refuses the file
strict = true

[[rules]]
id = "verified"
checks = "{software.verification,requirement.*}"

[protect]              # see "What to protect" below
paths = ["**/codeproof.toml", "**/pytest.ini", "**/.pytest.ini", "**/pytest.toml", "**/.pytest.toml", "**/tox.ini", "**/setup.cfg", "**/conftest.py", "**/pyproject.toml", "**/pytest.py", "**/unittest.py", "**/*.egg-info/**", "**/tests/__init__.py", "**/package.json", "**/.mocharc.*", "**/jest.config.*", "**/vitest.config.*", "**/vite.config.*", "**/babel.config.*", "**/.babelrc*", "**/postcss.config.*", "**/Makefile"]
```

```bash
codeproof gate --strict --policy release.toml --policy-digest "$PINNED" \
  --diff "$BASE_SHA" --evidence-key ci.pub.pem --report evidence.json
```

- **Give `--diff` a commit id** that the platform names (`github.event.pull_request.base.sha`, `CI_MERGE_REQUEST_DIFF_BASE_SHA`). A name such as `origin/main` works too, but whoever can push a tag of that name can make it mean two things: then the gate is refused (exit 2) until the ref is given in full (1.0.0-rc.7; before, the tag won). A test of the change can also move a branch in the clone it runs in ([below](#what-a-clone-itself-says)); the gate warns when the base is the commit that is checked out and nothing is uncommitted, so that it saw no change at all.

- **Use `--strict` in the pipeline.** A policy that is not pinned can be edited by the change it judges, which could remove `strict` along with everything else. The flag is out of its reach.
- Neither place can switch the other off, and no policy layer can drop what a layer above it asked for.
- The decision records `protection.strict`. `remediation` fails a fix that was gated less strictly than the original.

A report about code cannot be compared when:

- the gated repository does not contain its commit, as in a shallow clone. Without strict acceptance an earlier signed report counts there, because the commit might belong to another repository;
- there is no repository to compare with: `--repo` is not a git work tree, git refuses it (its "dubious ownership" check, in some containers), or the API was given no `repo_root`;
- it is a verification report that records no commit, and is about a directory outside the repository, or is not seen to be about the files here (1.0.0-rc.11, [below](#a-report-that-names-no-commit));
- it is any other report about software that names no commit: an AegisQ scan, policy check or diff, or since 1.0.0-rc.5 a formal log or the report of another tool;
- it is a remediation report that does not say which commit its fresh decision judged, or, at another commit, whether that decision was about code: one from before 1.0.0-rc.13, about a cluster and from a gate that was not strict, or from a decision that judged remediations itself ([below](#remediation));
- it is about configuration in files and names no commit (1.0.0-rc.6): a Terraform plan or Kubernetes manifests, or conftest, OPA or Kyverno results over files. Results observed in a cluster need none, nor do objects that a cluster returned (`kubectl get -o json`: each has a `uid` and a `resourceVersion`);
- it was made on a work tree with uncommitted changes (1.0.0-rc.6, below), also when that tree is the one the gate runs in (1.0.0-rc.14);
- it was made with another configuration than the one here, and source files lie beside its commit, or it was made in another checkout, and tracked files are edited here (1.0.0-rc.11).

`--commit` of `import aegisq`, `import formal`, `import opa`, `import kyverno` and `infra manifests` states the commit; `remote` records it.

Strict acceptance does not take an empty `--changed-files` list either (1.0.0-rc.4): a `git diff` that failed leaves one behind.

So a strict gate does not take evidence about a second repository, nor an acceptance report about a submodule's commit. Gate each repository on its own.

*Limits.* The commit is the word of whoever ran the import. Strict acceptance checks that the inputs were supplied, not that they are right: `--diff HEAD`, or a `--changed-files` list that leaves a file out, hides a change from it. A signature shows who sealed a report, not that they were entitled to decide.

### What to protect

A change is judged by the `codeproof.toml` that it brings with it. That file says which tests run, which files are left out and which requirements there are, so a change can drop a requirement, add a filter to `test_command`, or delete the file. CodeProof cannot tell such an edit from an honest one. Put the file under `[protect] paths` of the policy: the change then needs an approval. A strict gate warns when the change edits a `codeproof.toml` that no path of `[protect]` covers (1.0.0-rc.14).

The same holds for the files that configure the runner. `**/` before a name covers it at the top of the repository and in every directory below: `conftest.py` alone is only the one at the top, and `tests/conftest.py` can replace the call of every test (`pytest_pyfunc_call`), which no report shows. List those that your project has, and those that a change could add beside them: pytest reads a new `pytest.toml` before the `pytest.ini` that you have, and Mocha a new `.mocharc.js` before a `.mocharc.json`:

| Runner | Files |
|---|---|
| all | `**/codeproof.toml`, `**/Makefile`, and the scripts that `test_command` calls |
| pytest | `**/conftest.py`, `**/pytest.ini`, `**/.pytest.ini`, `**/pytest.toml`, `**/.pytest.toml`, `**/pyproject.toml`, `**/tox.ini`, `**/setup.cfg`, `**/pytest.py`, `**/*.egg-info/**`, `**/tests/__init__.py` (and that of a test directory with another name) |
| unittest | `**/unittest.py`, `**/tests/__init__.py` (likewise) |
| Node | `**/package.json`, `**/.npmrc`, `**/.mocharc.*`, `**/jest.config.*`, `**/babel.config.*`, `**/.babelrc*`, `**/vitest.config.*`, `**/vite.config.*`, `**/postcss.config.*`, `**/playwright.config.*`, `**/karma.conf.*`, `**/angular.json` |
| Ruby | `**/.rspec`, `**/.rspec-local`, `**/Rakefile`, `**/Gemfile`, `**/spec_helper.rb`, `**/rails_helper.rb`, `**/test_helper.rb` |
| JVM | `**/pom.xml`, `**/.mvn/**`, `**/mvnw*`, `**/*.gradle`, `**/*.gradle.kts`, `**/gradle.properties`, `**/buildSrc/**`, `**/gradle/wrapper/**`, `**/gradlew*`, `**/junit-platform.properties`, `**/META-INF/services/**` |
| Cargo | `**/Cargo.toml`, `**/.cargo/config*`, `**/build.rs`, `**/rust-toolchain`, `**/rust-toolchain.toml` |
| Go | `**/go.mod`, `**/go.work` |
| .NET | `**/*.csproj`, `**/*.csproj.user`, `**/Directory.Build.*`, `**/Directory.Packages.props`, `**/*.runsettings`, `**/global.json`, `**/nuget.config` |

The table has the files known to us and is not complete: look up what else your runner loads by itself. `Gemfile`, `buildSrc`, the scripts and settings of the Maven and Gradle wrappers, `global.json` and `nuget.config` are in it for what their tools document (they choose or build what runs), not because a forged result was tried with them (1.0.0-rc.15). Lock files are not in it: they say where a dependency comes from, the runner included, and change with every update. Protect them if an update is reviewed anyway.

A strict gate warns when a change touches a file of this table that no path of `[protect]` covers (1.0.0-rc.15). It is a warning and not a refusal: such files change for honest reasons too. It knows the names of the table only, not the scripts that `test_command` calls.

**Python: start pytest as `pytest`, not as `python3 -m pytest`.** With `-m`, Python looks for modules in the directory where it is started before its own, so a file of the change can take the place of any module that the runner loads, and no list has all of these names. `python3 -P -m pytest` (Python 3.11 or later) does not look there either. If the tests import code from that directory, name it in the settings of pytest (`pythonpath = .` under `[pytest]` in `pytest.ini`).

A file that changes often (`package.json`, `pyproject.toml`, `vite.config.*`, `build.rs`, `Directory.Packages.props`) then needs an approval often: moving the configuration of the runner to a file of its own keeps that rare. A path that matches no file of the repository gives a warning. For a name that is only there against a new file, that is expected; leave out the rows of runners that you do not use.

*Limits.* CodeProof does not protect against code written to deceive its own test run. The code under test, the tests and their helpers run together with the test runner, usually in the same process, and can change what it reports, also at the level `tested`. Isolated mode does not prevent this. Review changes from people you do not trust, also when the gate accepts them. No list of files covers the tests and the code that they call.

### A verdict without a run

`software.verification` is the verdict of `verify`. If no test ran for it (`--skip-tests`, or a project without a test command before 1.0.0-rc.14), it is about the source alone, and converted evidence has it as `static`, not `observed` (1.0.0-rc.14). The gate warns of such a verdict that passed, also in a report of an earlier release. Under strict acceptance it is unresolved where a rule, or `require_all_checks_pass`, relies on it. A policy that wants no more than the source says so:

```toml
[[rules]]
id = "source"
checks = "software.verification"
kinds = ["static"]

[protect]              # see "What to protect" above
paths = ["**/codeproof.toml"]
```

Such a rule takes a report that was made with `--skip-tests` on purpose, or whose command started nothing (`true`), and refuses one with a run. One about `static.findings` with a bound asks for no run, and only gets the warning. With requirements in `codeproof.toml`, `--skip-tests` is `INCONCLUSIVE`, whatever the policy says. *Limits.* Of a report of an earlier release the gate knows only two forms without a run: one that has no test run at all, and a command that is nothing but `true`, `echo`, a build or an installation. Another command that ran no test (`make lint`, `git --version`, a script) is in it as a run that passed, and so accepted, under strict acceptance too. So is evidence that an earlier release converted from a report whose command ran no test, `true` included. Make such reports again with this release. Converted evidence also says `observed` in any case: convert the report again for a rule with `kinds`.

### Requirements that count

Where the output of a test runner names no test, a requirement is `traced`: tests are mapped to it, and the suite exited with 0. That says nothing of a test that was never collected. Since 1.0.0-rc.11 a strict gate counts a requirement of a verification report, raw or converted, only from the level `tested` on: each mapped test was seen to run and to pass. A mapped test that is skipped in the source, and that no result shows passing, keeps the level at `traced` also when the skip was suppressed with a reason or fits `max_skipped_tests`, and `limitations` names it (1.0.0-rc.12; before, the other tests spoke for it). Below that, or without a level, it is unresolved, and the reason says what to do:

- use a reporter that names each test (`pytest -v`, `python -m unittest -v -b`, `go test -v`, `cargo test`, `node --test --test-reporter=tap`, `ruby test_x.rb -v` for Minitest), or give a JUnit file in `[project] results`;
- or say in the policy that less is enough. The rule above then becomes two, so that the verdict of the verification is still asked for:

```toml
[[rules]]
id = "verified"
checks = "software.verification"

[[rules]]
id = "requirements"
checks = "requirement.*"
min_level = "traced"

[protect]              # see "What to protect" above
paths = ["**/codeproof.toml", "**/pytest.ini", "**/.pytest.ini", "**/pytest.toml", "**/.pytest.toml", "**/tox.ini", "**/setup.cfg", "**/conftest.py", "**/pyproject.toml", "**/pytest.py", "**/unittest.py", "**/*.egg-info/**", "**/tests/__init__.py", "**/package.json", "**/.mocharc.*", "**/jest.config.*", "**/vitest.config.*", "**/vite.config.*", "**/babel.config.*", "**/.babelrc*", "**/postcss.config.*", "**/Makefile"]
```

A rule that states a `min_level` has said what it accepts. Every other rule that covers the same requirement still asks for `tested`, so take the requirements out of a wide pattern then: in place of `*`, name every check or prefix that the policy relies on. The evidence of `verify` always has `software.verification`, which fails for any finding that fails `verify`, and `tests.suite` when the tests were run. Name `contract.*` or `mutation` only where the pipeline runs with `--run-contracts` or `--mutation`: a rule that matches no check is unresolved. `static.findings` and `mutation` only count (`info`, they never pass), so a rule about one needs a bound, such as `checks = "static.findings"`, `metric = "total"` (or the id of a rule, `CP002`), `max = 0`; without one it stays unresolved. Evidence from other tools has its own prefixes, and what no rule covers is not looked at. `min_level` holds for every check that its rule covers, and only requirements have a level, so it cannot be stated in a rule about other checks as well. Keep those in the first rule: without `software.verification` a policy does not see a finding, such as a hardcoded secret, that belongs to no requirement.

What else rests on requirements goes by the same rule:

- `software.verification` is the verdict that all requirements are met. A rule about it relies on each requirement that no rule is about, and so does `require_all_checks_pass`. They are unresolved until those tests were seen to run, or a rule about `requirement.*` states the level that is enough.
- `tests.suite` says that the suite passed and nothing of requirements. It counts, and where no rule asks for the requirements, the decision has a warning that names those whose tests were not seen to run.
- `remote.tests` of `codeproof remote` says how the test command ended on the worker, and nothing of a single test. It counts, and a decision that rests on a report of this kind that passed warns of it (1.0.0-rc.12).

*Limits.* Two things do not lower the level of a requirement, and are not among its `limitations`: an entry of its `tests` that matches no test, beside one that does, and a test with its tag in a path that `[project].exclude` or a built-in exclude names (the gate warns of the files that are left out, not of the requirement). In both, the tests that are found speak for it. Both are settings, and a change can edit them: put `codeproof.toml` under `[protect] paths` of the policy, so that such a change needs an approval.

A requirement is not refused when one of its behavioural contracts held in the run (`--run-contracts`), when it is `confirmed`, or when the evidence is formal or statistical. Mutants that were killed are not enough without a runner that names its tests: they show that some test failed, and the report does not say which. The default gate and `verify` do not change: to have `verify` ask for a level, set `[thresholds] min_evidence_level`. Under strict acceptance, a policy layer cannot state a level below `tested` where the layers above it are silent ([OPERATIONS.md](OPERATIONS.md#which-layer-wins)).

### AegisQ reports

AegisQ does not record which commit it scanned, and CodeProof does not verify AegisQ's own signatures. What ties an imported report to a change is what the pipeline does:

```bash
aegisq scan --format json . > scan.json
codeproof import aegisq scan.json --commit "$(git rev-parse HEAD)" -o aegisq.json
codeproof seal aegisq.json --sign-key ci.pem
```

- The SHA-256 of `scan.json` is in the report's `sources` and in the decision's, so a file substituted later does not match.
- `--commit` becomes the subject's `version`. The gate then treats a report for another commit of the repository as stale. The commit is the word of whoever runs the import, and the report says so.
- Under strict acceptance, a report about code without `--commit`, or for a commit the repository does not contain, is unresolved. One for another commit of the repository is stale, and blocks.

### Stale evidence (1.0.0-rc.1)

A seal shows a report was not edited; it does not show the report is about the change being gated. The gate binds each report to the repository it judges (`gate --repo`, default `.`; `repo_root` in the API) when the report is about that repository: its recorded root lies inside the work tree, or the commit it records is one of the repository's commits.

- A verification report's `git_commit`, and an acceptance report's subject `version` when that is a full commit id, must be the repository's `HEAD`. A verification report naming a commit the repository does not have (a shallow clone, another branch not fetched) cannot be confirmed as this change and is stale too. For a report rooted in a submodule, the submodule's own repository is used.
- A verification report whose root is inside the work tree must still match it: when it used the same configuration, `source_tree_hash` is recomputed as `check-proof` does. Where the recorded `manifest.input_tree_digest` differs, uncommitted edits of tracked files make the report stale, and the note names them. A report or policy written into the tree after `verify` is not mistaken for a change.
- A report made with `evidence --from` keeps what the verification report records of its tree (`scanned`) and is compared in the same way (1.0.0-rc.6). One converted by an earlier release has only its commit.
- A verification report records whether its tree had uncommitted changes, and which of them bear on the result: edits of tracked files, and source files that git does not track (`manifest.uncommitted`, 1.0.0-rc.6). Its commit then does not name what was scanned, and the commit is what gets merged: it can be broken where the tree is not, as when a step of the pipeline generates or formats a tracked file before `verify`. So a strict gate leaves the report unresolved, and any other gate warns. Commit first, then verify and gate. Until 1.0.0-rc.13 the report counted without a word while the tree was still the same. When those files are not here with the same content (the gate runs in another checkout, or an edit was taken back), the message says so. `remediation` is inconclusive about a fix that was judged in this state, and `export intelos` exports no pass.
  - Untracked files that `[project].exclude` or the built-in excludes name do not count, nor do other untracked files that are no source, such as the results of other tools. List generated or vendored code that you do not commit in `[project].exclude`; the gate can then run in a clean checkout. The gate reads `codeproof.toml` at the root that was verified. It does not know the file that `verify --config` named, only whether the source files beside the commit are those that the report recorded: when they are not, it names them, and `exclude` in `codeproof.toml` is where to list them.
  - Both the tree before the tests and the one after them count: what was edited before the script started counts also if the script undoes it at its end (1.0.0-rc.14). What the script itself changes and puts back before it ends is not seen: the script is part of what is judged, so review it like code.
  - `HEAD` has to be where it was. A script that leaves another commit checked out (`git checkout main` at its end) made its report name a commit that no test ran on. What differs between the two commits now counts as uncommitted, and the message says that `HEAD` moved (1.0.0-rc.14). Another branch at the same commit, or a commit with the same files, is no difference.
  - A tracked file that differs from the commit before or after the run is an edit, also a file of test results that `[project] results` names: keep results untracked (`git rm --cached <file>`, and have git ignore it). One that is written again with the same content is no edit.
  - A changed executable bit is an edit, as after `chmod +x gradlew` in a step of the pipeline. The message marks such a file with `mode only` when the gate runs in the tree that was verified; from another checkout the kind of an edit is not known. Commit the bit: `git update-index --chmod=+x gradlew`.
  - A file that git does not track and that is no source file (test data, say) is not among them.
  - Files in submodules count, and all source files of a git repository that lies in the tree without being a submodule.
  - An edit counts also where git was told not to look (`git update-index --skip-worktree`, `--assume-unchanged`; 1.0.0-rc.11). Such a file is compared like any other: other line ends than those that a checkout writes are an edit, and so is a file that is gone.
  - A file that a sparse checkout leaves out is no edit. The commit has it, though, and the tests ran without it: `verify` says among its limitations how many there are and names one, and the gate has that among its warnings.

Stale evidence is graded `broken`, with a note `stale: the report is for commit <A>, but the repository at <path> is at <B>` (or naming the tree that changed). Like a broken seal, every passing or informational check becomes inconclusive, so the policy's `on_inconclusive` decides; with `require_signed_evidence` it blocks. It is never silently accepted.

The grade reuses `broken` rather than adding a `stale` value: the decision schema enumerates the grades, and a new value would need a new decision schema version ([DEPRECATION.md](../DEPRECATION.md) rule 4). Read the note to tell the two apart.

Not bound, unless acceptance is strict: a report about another repository (its root is elsewhere and its commit unknown here), an acceptance report about software or configuration without a commit id, and a `--repo` that is not a git work tree. Reports about a model, an agent, a dataset or a running system are never bound to a commit. Re-run `verify` (or the producer) at the commit you gate.

### A report that names no commit

Where `verify` cannot use git, because it is not installed or refuses the checkout ("dubious ownership", in some containers), its report names no commit. `verify` says so among its limitations (1.0.0-rc.11). Make git usable there: install it, or name the checkout in `safe.directory`.

Such a report counts for the gated tree only as far as everything that it recorded is seen to be the same now: the configuration, the sources, and the other files that the tests could read. Until 1.0.0-rc.10 the sources were compared only while `codeproof.toml` was the same, and other files only while an edit was not committed, so that an old report could pass for other code.

| Here, compared with the report | Default | Strict |
|---|---|---|
| Everything is the same, but for files that git does not track and that came later, such as the report itself, or that the run wrote as `[project] results` | counts | counts |
| The sources differ under the same configuration, or tracked files have uncommitted edits | stale | stale: a block |
| The configuration differs, or another file was changed, added or removed in a commit, or one that git does not track was there before the run and is another now | warning | unresolved |

A log that each run writes again is of the last kind from the second run on. The message names the files that git does not track, the last written first: have git ignore such a file.

What the report did not record cannot be compared. The gate warns of it, and refuses nothing, also with `--strict`:

- a tracked file that `.gitignore` or a built-in exclude names (`build/`, `dist/`, `target/`), which `verify` cannot tell from an untracked one without git;
- a tracked file in `.codeproof/`, and whether a file is executable. Of these the gate cannot see a change: the limitation says so;
- what lies outside the directory that `verify` was run on.

A report with a commit has none of these gaps.

### Which directory a report is about (1.0.0-rc.10)

A verification report covers the directory that `verify` was run on, which need not be the whole repository. The gate says so for each such report, in its output and in the `note` of the report's entry in the decision's `evidence`: `about the directory tools/x alone`. The path alone is not believed, since another checkout, or another directory in a container, can have the same: the gate compares the sources of the report with those here, of the directory at that path, of the top, and of the directories that the end of the path names. A checkout inside of the repository, such as a git worktree, is not one of its directories. Where none of them has the same sources, the note and the warning say that it is not known which directory the report is about. A directory elsewhere can have the same sources and be tested in another way: where the configuration is not the one here, the note says `made with another configuration`. It refuses nothing either.

When no verification report is about the top of the repository, the decision has a warning. It refuses nothing, because the only project of a repository may lie in a directory. To require more, name in the policy what the report must show (`checks = "requirement.ADD"`).

## Approvals (version 2)

`codeproof approve` signs, with the approver's key:

```
["codeproof-approval:v2", <policy digest>, <changes digest>, <approved_by>, <expires_at>]
```

The changes digest has one line per protected path the change touches: `path<TAB>sha256:<content>`, `path<TAB>deleted`, `path<TAB>link:sha256:<target><TAB>leads:<path>` for a symbolic link, or for a submodule `path<TAB>gitlink:<commit>`. A path that is checked out in another way than at the base ([below](#how-a-protected-file-is-checked-out)) has `checkout:sha256:<how>` there, after its content if that changed too. For links there is a line more for each file that they [lead to](#links) and that the change does not touch itself, with its mode and its object in git. One that the change touches has the line of any other file, with its content alone. A Git LFS file has the SHA-256 and the size of its content, whether that was fetched or not (1.0.0-rc.10). A link or a submodule that a directory took the place of is `deleted`, and the files in that directory have lines of their own; so is a file. Where they are not protected themselves (`**/a`, and `golden/a` is a directory now), nobody would see what is added there later, and no approval can cover it: `approve` says that it is a directory. Protect `**/a/**` as well then. A name with a control character, such as a line end, is written escaped. The gate recomputes it from the work tree, so an approval:

- covers the approved bytes only: changing a protected file again after approval blocks. So does changing what a protected link leads to (1.0.0-rc.10; before, an approval bound where a link points and not what is there). `approve` says where each link leads;
- names its approver under the signature: editing `approved_by` breaks it;
- covers content, not permissions: when a file that the change touches gets or loses its executable bit in a later commit, the approval still holds, also for a file that a protected link leads to. `git diff` shows the mode;
- is refused for a submodule with uncommitted edits, which its commit does not describe (1.0.0-rc.2);
- is refused for a protected path whose name is not valid UTF-8, because it could not name the file (1.0.0-rc.2);
- comes from someone other than the gate: `gate` refuses an `--approver-key` that is its own `--sign-key` (1.0.0-rc.2);
- expires (`--valid-for`, default 168 hours): extending `expires_at` breaks the signature, and an expired approval blocks.

Approvals that an earlier release made stay valid, with three exceptions, which have to be approved again: one of a link (the message says so), one of a file whose name has a control character, such as a TAB or a line end, and one of a Git LFS file, which still holds only where the file lies as it did for the approval, fetched or as a pointer.

Commits are deliberately not signed: a rebase that leaves the protected content unchanged stays approved, and one that changes it does not.

*Limits:* so an approval is one of a state of the protected files under a policy, not of one change. Until it expires, whoever can hand it to the gate can use it again:

- in another repository that has a policy with the same bytes and the same paths. Give each repository a policy of its own (its `name` is enough), or approver keys of its own;
- to delete what a file holds by then. The line `path<TAB>deleted` does not say what was deleted, so the approval to remove an empty file covers the removal of a full one at that path;
- to go back: after content B was approved, and then C, the approval of B covers a change from C to B.

Keep `--valid-for` short, and pass the approval of the change at hand only: do not let the change under review say which file is given to `--approval`.

Version 1 approvals (before 0.23) bind path names only. They are refused unless the policy sets `[protect] accept_v1_approvals = true`. That switch is for migration; re-approve with `codeproof approve` and remove it.

## Trust files belong outside the repository

The keys, the keyring, the revocation list, and the transparency log and its checkpoint decide whom the gate believes. Keep them, like the policy, where the change under review cannot write. `[protect]` is not enough for them: with an approver key of its own, a change approves the edit of that key as well.

For such a file inside the repository (`--approver-key`, `--evidence-key`, `--layer-key`, `--layer-key-for`, `--keyring` and the keys it names, `--revoked`, `--log-key`, `--log-checkpoint`), since 1.0.0-rc.6:

- one that the change does not touch is used as it is. With `--diff` its content is compared with the base, whatever `git diff` lists: git does not read a file whose size and time are those it noted, or that it was told to pass over (`--assume-unchanged`);
- one that the change touches is read as it was at the `--diff` base, and the decision has a warning that says so. So the old key can approve its replacement, and a new key never approves its own introduction;
- one that the change brings in, that is reached through a link the change touches (each link of a chain counts), or that is touched while only `--changed-files` was given, is refused (exit 2). An untracked file that git does not ignore counts as brought in;
- one in a submodule is read at the commit the submodule had at the base. One whose place held a link then, or a submodule that is not checked out, is refused;
- a `--log` must still begin with the entries it held at the base. Entries may follow them, as the gate's own do, and line ends do not count. A branch that lacks entries because it is behind its base is refused too, with a message that says so: bring it up to date, or keep the log outside the repository.

The API has no base to read from: it refuses a touched `evidence_key` or `approver_key`.

*Limit:* a file that git ignores is not among the changed paths, so a build step that the change ships can still write it unseen. The list of other changed files, also of those that `[protect]` covers, is git's: a step that runs before the gate can hide an uncommitted edit from it, and with write access to `.git` more than that ([below](#what-a-clone-itself-says)). Run the gate in a checkout of its own. Without `--diff` or `--changed-files` the gate does not know what the change touches.

## Remediation

`codeproof remediation` additionally requires that the fresh decision:

- was made under the same policy bytes and the same organisation and team layers: every entry of `policy.layers` (name, digest, serial, signing key) must match the original's. A fresh decision that drops, adds or changes a base layer fails `same_policy`;
- checked protection at least as strictly as the original (`changed_paths_checked`, `policy_digest_pinned`, `strict`): fails when the original had a check the fresh one lacks, and is inconclusive when neither had `changed_paths_checked` or `policy_digest_pinned`. Two decisions that were both not strict pass here, and the report says so: `fresh_strict` of `remediation.outcome` is `false`, and its reasons repeat what the fresh gate warned of (1.0.0-rc.12). A strict gate leaves such a report unresolved, and one from before 1.0.0-rc.12, which does not say: gate the fix with `gate --strict` and run `codeproof remediation` again. The default gate takes both. Both must have compared the change with the same commit (`protection.changed_paths_base`, 1.0.0-rc.7), or the fresh one with a later commit that has nothing of the change in it, as when `main` has moved on and the fix was rebased. What was written after `--diff`, a name or an id, does not matter. After `--diff main` for the change and `--diff HEAD` or `--diff fix~1` for the fix, the fix may hold a protected change that nobody saw: a base that contains the commit the original judged (`protection.changed_paths_head`), or a part of the change before it, is inconclusive. Whether it does is looked up in `--repo` (default: the current directory), which needs the full history (`fetch-depth: 0`); a shallow clone, or none, is inconclusive when the bases differ. In a GitHub `pull_request` run the judged commit is normally not in any later clone: `actions/checkout` checks out a merge that GitHub made for that run. The decision therefore also records the parents of a merge (`protection.changed_paths_parents`), and those that are not in the old base are looked up in its place. When neither the commit nor all of its parents are in the clone, as after a rebase, the answer is inconclusive. Running the fresh gate with `--diff <base of the original>` always works. Decisions from before 1.0.0-rc.7 do not record the commit; there the names after `--diff` must be the same. The report names the commit that the fresh decision judged (`judged_commit` of `remediation.outcome`, 1.0.0-rc.10), and `export intelos` binds it;
- was made from evidence that a commit holds (1.0.0-rc.14): where a report was made with uncommitted changes, `remediation.outcome` is inconclusive. Commit the fix, then verify and gate it;
- judged new evidence: a different subject version or digest, or different evidence bytes. Re-gating the same evidence is not a fix;
- left no evidence out (1.0.0-rc.2): it judged at least as many different reports as the original, and every check that did not pass there was judged again, as often as before. A finding or resource that is simply gone counts as fixed only when the same kind of check ran again;
- judged each report again when several share a subject and a check id (1.0.0-rc.6). The paths of their files have to show it: each fresh file has a word that only one of the original files had, alone or with a number added (`staging.json` and `prod.json`, then `staging2.json` and `prod2.json`). A word that all fresh files have, such as their directory, does not count. Otherwise the result is inconclusive. Better, give each its own subject name.

The gate holds a remediation to the commit that its fresh decision judged (1.0.0-rc.13), like a report about software: at another commit it is stale, and where that commit is not known it is unresolved under strict acceptance and a warning by default. That holds whenever the fresh decision had evidence about code, in whatever order the reports were given to it; the report is then about that code, not about the model beside it. `judged_code` of `remediation.outcome` is `false` when there was none (a model, an agent, a data set): such a remediation counts at a later commit too. For a cluster it is so only after `gate --strict`: another gate does not know whether infrastructure without a commit is a cluster or files, and the attribute is left out. So it is when the decision judged a remediation and no subject is code: what that one rests on is not known. Before, the first report given to the fresh gate decided, and a model there made the remediation of one change count for every other.

*Limit:* history shows commits, not contents. When the change itself was merged as another commit (a squash, a cherry-pick), a base after that merge hides it. So does a base with a rebased copy of a part of it.

*Limit:* a decision records the bytes of a report, not which run it describes. A passing report of another run with the same check ids can stand in for the failing one.

## Packs

`pack verify` holds every installed file to the **signed** bundle stored beside it, not only to `codeproof.packs.lock`, which is unsigned. Integrity fails when an installed file differs from the bundle's per-file `sha256`, a bundle file is missing, a file is installed or locked that the bundle does not ship, or a lock entry disagrees with the bundle. When the stored bundle's attestation does not verify against a trusted key, integrity is at best inconclusive. The lock can be written by anyone who can write to the repository: a file that it names is read only if it is a regular file in the directory of its pack, reached through no symbolic link, and an entry that names anything else fails (1.0.0-rc.14).

## Protected paths

`[protect] paths` are normalised when the policy loads: a leading `./` or `/` is dropped, and a pattern that ends in `/` or has no glob metacharacter also covers everything under it (`golden`, `golden/`, `./golden/**` and `/golden/**` all protect `golden/data.jsonl`; `golden.lock` still protects that file).

A changed path that differs from a protected one only in upper and lower case is protected too (ASCII letters since 1.0.0-rc.6, any since 1.0.0-rc.7): on Windows and macOS `Golden/data.jsonl` is written over `golden/data.jsonl`. So is one that differs in what they leave out of a name (1.0.0-rc.9): dots and spaces at its end (`golden./x`), and code points that are not seen. So is one that differs only in how an accented letter is written, as one character or as a letter with an accent after it (1.0.0-rc.7): macOS takes the two for one name. Which letter the two parts make is not worked out: another accented letter in the same place counts as the same, so at worst a path too many is protected. `?` and a class (`[…]`) match such a letter as well as a plain one; a class that has one in it matches any single character where a name has letters outside ASCII.

Since 1.0.0-rc.7 a pattern with brackets or braces is read both ways, as a glob and as the name it spells: `app/[id]/route.ts` protects the file of that name and, as before, `app/i/route.ts`. To mean the brackets only, write `app/[[]id[]]/route.ts`. The gate warns when a protected path matches no file of the repository and none of the change in any of its readings, as a misspelt one does. Only the repository's own policy is looked at: an organisation's layer protects paths that some repositories do not have.

The list of `gate --changed-files` and the API's `changed_paths` and `changed_submodules` are read alike: one path per entry, from the top of the repository, as git prints it, quoted or not. They are normalised as `[protect] paths` are (`golden//x`, `golden/./x`), for the trust files as well, and a directory (`golden/`) counts as a change of everything below it. One that is no longer there needs the `/` at the end to be known as a directory by a pattern such as `*.lock`. An absolute path, one with `..`, one that names the repository itself (`.`) and a line of `git status` are refused.

### Links

A protected path stands for the bytes that someone who opens it gets (1.0.0-rc.10). When `golden/a.json` is a symbolic link to `shared/v.json`, a change of `shared/v.json` is a change of a protected path: the decision names `shared/v.json` and says that `golden/a.json` leads there. This holds

- for each link on the way, and for what the last one leads to: a file, a directory with all that is in it and all that links in it lead to, or a submodule;
- when a directory above the protected name is the link (`golden` leads to `shared`, `golden/v.json` is protected). A pattern then counts for the names that the files have through the link;
- for what was reached at the base as well as for what is reached now, in the commit, the index and the work tree. With a list of changed files, and without its base, the links are those there are now.

Where git does not let the gate read the links (it refuses the checkout, or there are only the files, without `.git`), the output, the warnings of the decision and the answer of the API say so (1.0.0-rc.11). With strict acceptance the protection is then unresolved. Where there is no checkout at all, as in a job that has only the list of changed files and the policy file, it is a warning there too.

The links are resolved from what git tracks, as a system does it, and letter case is not regarded. What is not followed gives a warning and refuses nothing:

- a link that leads out of the repository, or into a submodule and out of that again;
- a link to something that git does not have here. Once that is added, it counts;
- a link that goes round in a circle, or takes more than 40 steps;
- a link to a directory that it lies in itself, when a pattern protects all behind it (`golden/up` leads to `..`, for `golden/**`). Otherwise everything there would be. This is judged for each pattern by itself, so one more pattern never takes from what another protects. A pattern for some names is followed there too: with `**/golden/*.json` and `m/golden` leading to `.`, `m/x.json` is protected.

The first three are said only of a link that a pattern has a word for: the pattern names the link itself, or a part of the pattern before its last one matches a part of the link's path. `**/golden/*` warns of `m/golden`; `*.lock` could match behind any link, and warns of none.

How much is looked at behind links has a limit for each pattern: 20,000 names, and eight more for each file of the repository. Each directory is looked through once for each thing that the pattern has still to match there, however many links lead to it, so a pattern for some names (`**/golden/*.json`) stays far below that. One with many `*` or `?` and no fixed beginning (`**/` and thirty `?`) can reach it where directories link each other. Then no link to a directory is followed for that pattern, and a warning names it: a file that it matches only through such a link is not protected by it. What it matches by its own path is, and so is what a link leads to that it names itself. A beginning (`golden/…`) avoids this.

A change that brings a pattern to that limit needs approval: it is not known any more what the pattern protects, so everything that the change touches counts as protected, and the decision says why. With a list of changed files and no base, the repository without the listed files stands for the one before. Where the limit was reached before the change, only the warning is left, also with `--strict`: it would otherwise refuse every change from then on. To have none of that, treat the warning as a mistake in the policy and give the pattern a beginning.

*Limits:* the links inside a submodule are not followed, whether the submodule is protected or a link leads to it: a change of what they lead to outside it is not seen. Nor are the files of a repository that lies in the work tree and is not a submodule: a link into it leads to nothing that git has. When the target of a link has an accent as a character of its own (`e` and U+0301) and the file name has it in the letter (`é`), the two are taken for different names, although macOS takes them for one; the gate then says that the link leads to nothing. The time grows with the number of links and of the files in the directories that they lead to: 30,000 files and 20,000 links take some seconds, and fifty patterns without a fixed beginning ten more.

### Which states are compared

What a gate judges is the commit as well as the work tree. With `--diff` a file counts as changed when it differs from the base in the commit that is checked out, in the index **or** in the work tree. Until 1.0.0-rc.9 only the work tree was looked at: a protected file that a commit replaced and that was then put back in the work tree was no change. Files marked `--assume-unchanged` or `--skip-worktree` are looked at too, unless a sparse checkout leaves them out; other line ends alone do not count for these.

An approval binds the content in the work tree. Where the file in the commit or in the index is neither as at the base nor as in the work tree, it binds that state as well, and `approve` says so; such an approval holds for this state only. To be deleted is such a state: the approval of a content does not cover a commit that deletes the file, also when a step before the gate writes it again. Commit first, then approve.

### How a protected file is checked out

Since 1.0.0-rc.9 a protected file counts as changed when its content, **or anything in the repository that decides which bytes a checkout writes for it**, is not what it was at the base. `*.sh text eol=crlf` in a new `.gitattributes` breaks a protected `ci/check.sh` in every fresh clone, and git lists `.gitattributes` alone as changed.

`gate --diff` and `approve` ask git what it does with each protected file at the base and now, in the commit, the index and the work tree. They compare:

- the attributes `text`, `eol`, `crlf`, `working-tree-encoding`, `ident` and `filter`, whichever `.gitattributes` or macro they come from, and also when one is taken away;
- the same with patterns read without regard to letter case, and any `.gitattributes` whose name or directory only Windows or macOS take for the real one (`.GitAttributes`, `golden./.gitattributes`), or that is a symbolic link, which git followed before 2.32;
- for `.gitattributes`, `.lfsconfig` and `.gitmodules` that are links, what they lead to: any change of that counts, also in a comment (1.0.0-rc.10);
- the same as git reads it from a file and from the index: it skips a byte order mark and reads on after a NUL only in a file;
- the settings in `.lfsconfig`, for a file that has a filter. A comment there changes nothing; any other setting counts, also one that is about other files;
- for a submodule its `path`, `url`, `branch` and `update` in `.gitmodules`.

An edit of these files that changes nothing for a protected file is no protected change. The decision lists the affected files and names the file that decides. Take that edit back or have it approved: `approve` lists the same files, and the approval holds for this way of checking them out.

With `--changed-files`, and with the API, what `.gitattributes` said before is not known. Every protected file below a changed one then counts, for `.gitmodules` every protected submodule, and for `.lfsconfig` every protected file with a filter. Use `--diff`, or give the API `changed_paths_base` (the commit the list was made against) together with `repo_root`. If the list names a file such as `.gitattributes` that is at that base as it is now, the base is not the one the list was made against, and it is left out of account. Without `repo_root` the changed `.gitattributes` itself counts when a protected file can lie below it.

In a fresh clone git compares a file with its content in the repository when their times do not tell whether it was edited. The gate runs no filter, so it checks such a file itself: one that is what a checkout writes, or that has the size and SHA-256 in its Git LFS pointer, is not changed. This holds for the work tree only, and only for a file that a tracked `.gitattributes` gives to Git LFS.

An approval of a file that changes in content and in how it is checked out binds the bytes in the approver's work tree. If those need not be what a clone has, `approve` says so. Commit the change and approve it in a fresh clone.

*When you upgrade:* a change that adds `* text=auto` to the top `.gitattributes` blocks every protected text file, because Windows then checks them out with other line ends. Have it approved once, or leave the protected files out of it with a line below (`golden/** !text`).

*Limits:*

- What a machine is told outside the repository is not part of a change: `core.autocrlf`, `.git/info/attributes`, the user's attributes file, and the program behind a `filter`.
- The gate does not know the files in which other tools say what they fetch (DVC, git-annex, `.sops.yaml`). Protect them as well.
- `export-ignore` and `export-subst` change archives (`git archive`), not a checkout, and are not compared.
- A file made by another filter than Git LFS (git-crypt) can still count as changed in a fresh clone, or an approval of one be refused. `sleep 1; git update-index --refresh` settles it, before `approve` in a fresh clone and before the gate. Without the wait it does not: git trusts the time of a file only when the index is at least a second newer.
- The short names that Windows gives long ones (`GITATT~1`) are not known here.
- In a partial clone (`--filter=blob:none`) the gate stops with an error when an attributes file that the change touches has not been fetched.

### What a clone itself says

`.git` is not part of the commit, but whoever can write there decides what git says of it: a tool that ran before the gate, or a test of the change that `verify` ran in the same clone. The gate does not use replacement objects (`git replace`, `refs/replace/`) or grafts (`.git/info/grafts`), which give a commit another content or other parents (1.0.0-rc.10; before, a replaced base hid a committed edit). What it cannot tell:

- a branch, a tag or `HEAD` that was moved. If the base was moved to the commit that is checked out, there is a warning; to another commit, there is none;
- an object file under `.git/objects`, or in a store that `.git/objects/info/alternates` names, with a content that is not that of its id: git does not always check this when it reads one;
- `.git/config` (`core.worktree`, the settings of filters), `.git/info/attributes` and `.git/info/exclude`: these can hide an uncommitted edit or an untracked file, not what is committed.

So give `--diff` the commit id that the platform names, and run the gate in a clone in which nothing of the change was run: a job of its own that is handed the signed reports.

## Compare

`codeproof compare` reports as regressions:

- requirements present in the baseline and missing from the current report (`removed_requirements`);
- an overall verdict that got worse (`verdict_downgrade`, for example `PASS -> INCONCLUSIVE`);
- a changed `codeproof.toml` (`config_changed`): the current report was judged by a different bar;
- weaker evidence: a suite that no longer passes, a gate that now fails or is undecided, missing mutation or coverage evidence, and since 1.0.0-rc.4 a requirement whose evidence level dropped (`tested` to `traced`) or that lost both tests and assertions, a mutation run without a score (unless a diff left nothing to mutate), and a project whose tests are no longer found.

A comparison of reports with different scopes says so in a note and is no regression by itself: a current report limited by `--diff` against a full baseline, or a requirement whose assertions are now in fewer tests. Since 1.0.0-rc.7 it also notes when fewer tests were found, or when line coverage is lower. Such a report says nothing about findings outside its diff, so those are not listed as resolved.

Since 1.0.0-rc.5 a finding that only moved, to another line or file, is the same finding, and a rise in suppressed findings is noted.

## Configuration

Unknown keys in `codeproof.toml` are an error (since 0.23): a misspelt key silently disables the setting it meant. Unknown keys in a release policy have been an error since 0.22.1.

## Not covered

- Who ran a command. Keys identify keys; bind keys to people in your key management.
- Freshness of anything outside the root: services, datasets fetched at test time, the network.
- Truth: a signed report of a flaky or vacuous test suite is still flaky or vacuous. The analysis rules address that, not the seals.
