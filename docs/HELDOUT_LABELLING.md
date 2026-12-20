# Labelling guide for the held-out corpus

The held-out corpus (`fixtures/heldout`) measures CodeProof on code its
authors did not choose and labels they did not write. It is the only
evidence of accuracy that is not built by the people who build the
detectors. [ACCURACY.md](ACCURACY.md) is author-built; 1.0 waits for this
corpus, and an author-built set is never substituted for it.

## Who may take part

Anyone who is not a CodeProof author. The authors are listed by handle in
`fixtures/heldout/heldout.toml`; the loader refuses a case whose
contributor, labeller or adjudicator is one of them. A handle is the GitHub
account of the person: the contributor is the account that opens the pull
request, and each labeller confirms their label from their own account on
that pull request (a review comment quoting the case id and the label).
Reviewers check that before merging. The file cannot prove identity on its
own; the review trail is the record.

## What a case is

One excerpt (a single file, or a small project for rules that run a test
suite) and one rule. The question asked is: **does this excerpt contain the
defect the rule's definition describes?**

- **positive**: yes, by plain reading of the rule's definition in
  [RULES.md](RULES.md).
- **negative**: no. The most useful negatives are near misses: code that
  looks like the defect but is not one (a test that asserts on a
  computed value, not on its own input; a placeholder that is really
  documented behaviour).

Real code is preferred: an excerpt of a public repository, pinned to a
commit (`source` is a URL whose path names a 40-hex commit), under a
licence that allows redistribution (`license`). Written cases are allowed
when real ones are hard to find, marked `origin = "authored"` (authored by
the contributor, not by CodeProof's authors).

## How to label

1. Read the rule's definition in RULES.md, and nothing else about the
   rule: **do not run CodeProof on the case, and do not read its source**.
   A label that agrees with the tool because it was read off the tool
   measures nothing.
2. Read the excerpt as a reviewer would. Decide positive or negative from
   the definition alone. If the definition does not settle it, say so in the
   review; the case may be a bad case rather than a hard one.
3. Do not look at the other labeller's label before giving yours.

## The two labels

Every case carries exactly two labels, from two different people, neither
of them an author. The contributor may be one of the two.

```toml
[[case]]
id = "cp009-kotlin-h01"
label = "positive"
language = "kotlin"
file = "kotlin/h01_assert_own_input.kt"
path = "src/test/kotlin/OrderTest.kt"
origin = "real"
source = "https://github.com/OWNER/REPO/blob/<40-hex commit>/src/test/kotlin/OrderTest.kt#L10-L30"
license = "Apache-2.0"
contributor = "some-handle"
labels = [
  { by = "some-handle", label = "positive" },
  { by = "another-handle", label = "positive" },
]
```

When the labels agree, `label` is that label. When they disagree, a third
person who is not an author reads both arguments and settles it: their
handle goes in `adjudicated_by` and their verdict in `label`. Disagreements
are kept, not dropped: they are what the agreement statistic counts.

## How agreement is judged

`bench --suite heldout` computes Cohen's kappa between the two labels over
every case (the labels of a case are ordered by the labeller's handle to
fix the two slots). Kappa corrects raw agreement for the agreement two
people would reach by chance given how often each says "positive".

The run is **INCONCLUSIVE** (exit `3`) when:

- the corpus has no cases;
- it has only positives or only negatives (recall or specificity cannot be
  measured from one side);
- kappa is undefined (every label is the same, so chance agreement is 1);
- kappa is below **0.6**. Labels that two careful readers agree on less
  than that are not a reference to score a tool against; the fix is better
  cases or a clearer rule definition, not a different threshold.

Otherwise it reports MEASURED, with per-rule recall, specificity and
precision and their Wilson 95% intervals in [HELDOUT.md](HELDOUT.md).

## What the authors may and may not do

- They may review a held-out pull request for format, licence and the
  identity trail, and reject a case that breaks the rules above.
- They may not write, label, adjudicate or edit the label of a held-out
  case, and may not tune a detector on one. A detector change that fixes a
  held-out error is measured on the next contribution, not on the case that
  exposed it, and the changelog says which cases it was exposed by.
