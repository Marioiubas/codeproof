# Held-out corpus

Cases contributed and labelled by people who are not CodeProof authors.
`codeproof bench --suite heldout` scores the detectors on them and writes
[docs/HELDOUT.md](../../docs/HELDOUT.md).

The corpus is empty until the first external contribution is merged, and
the run is INCONCLUSIVE (exit 3) until then. It is never filled with
author-written cases: those belong in `fixtures/bench`.

Layout and fields are the same as `fixtures/bench` (one directory per rule,
holding a `cases.toml` and the case files) plus three fields per case:
`contributor`, `labels` (exactly two, from two different labellers) and,
when the two labels disagree, `adjudicated_by`. How to label, and how to
submit, is in [docs/HELDOUT_LABELLING.md](../../docs/HELDOUT_LABELLING.md)
and the "Contributing held-out cases" section of
[CONTRIBUTING.md](../../CONTRIBUTING.md).
