# Vendored SARIF 2.1.0 JSON schema

`sarif-schema-2.1.0.json` is the official JSON schema for the Static Analysis
Results Interchange Format (SARIF) 2.1.0, used by
`tests/v380_robustness_tests.rs` to validate the SARIF that `codeproof verify`
and `codeproof scan` produce, offline and on every platform.

- **Source:** <https://github.com/oasis-tcs/sarif-spec>, file
  `sarif-2.1/schema/sarif-schema-2.1.0.json` at commit
  `d428b42f8d4770c02cad2978d55b17252462eb2b` (fetched 2026-12-20).
  Raw URL: <https://raw.githubusercontent.com/oasis-tcs/sarif-spec/d428b42f8d4770c02cad2978d55b17252462eb2b/sarif-2.1/schema/sarif-schema-2.1.0.json>
- **Identifies itself as:** `https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json`
  (SARIF 2.1.0 Errata 01, OASIS Standard), JSON Schema draft-04.
- **SHA-256:** `c3b4bb2d6093897483348925aaa73af03b3e3f4bd4ca38cef26dcb4212a2682e`
- **Licence:** an OASIS work product, copyright OASIS Open, made available
  under the OASIS Intellectual Property Rights Policy (the sarif-spec
  repository's `LICENSE.md`; the TC works in RF on RAND mode). The OASIS
  copyright notice permits copying and distributing the specification and
  derivative works that implement it. It is test data only: it is not part
  of the published crate (`tests/**` is excluded from the package).

The file is byte-for-byte the upstream one; do not edit it. To update it,
replace it with a newer upstream copy and update the commit and hash above.
