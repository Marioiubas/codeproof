# Pending fuzz crashes

Inputs the fuzzers crashed on whose fix belongs to code another change in
progress owns. The replay test (`tests/v380_fuzz_regressions_tests.rs`)
does not read this directory. Each input moves to
`fuzz/regressions/<target>/` in the change that fixes it; see
`docs/FUZZING.md`.

| Input | Found by | What it triggers | Fix |
|---|---|---|---|
| `frontend/js-unterminated-test-name-multibyte` | `frontend`, 2026-12-20 (`-s none`, about 20 minutes in) | JavaScript, `src/main_test.js`, source `it('\xff` + newline + `)`: the unterminated test-name literal ends in a multi-byte character (here U+FFFD; `it('é` + newline + `)` as valid UTF-8 does the same), and `js_name_text` in `src/analyzer/decl.rs` slices `&raw[1..raw.len() - 1]` inside it: `end byte index … is not a char boundary`. `codeproof scan` reports "internal analyzer error … This is a CodeProof bug" for the file. | Strip the delimiters by character (`strip_prefix` then `strip_suffix` over the three quote characters, each falling back to the text unchanged) instead of by byte offset. With that change the replay passes. |
