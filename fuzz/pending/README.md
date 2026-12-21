# Pending fuzz crashes

Inputs the fuzzers crashed on whose fix belongs to code another change in
progress owns. The replay test (`tests/v380_fuzz_regressions_tests.rs`)
does not read this directory. Each input moves to
`fuzz/regressions/<target>/` in the change that fixes it; see
`docs/FUZZING.md`.

None at present. The first one, `frontend/js-unterminated-test-name-multibyte`
(a JavaScript test name ending in a multi-byte character inside an
unterminated literal), was fixed in 0.38.0 and moved to
`fuzz/regressions/frontend/`.
