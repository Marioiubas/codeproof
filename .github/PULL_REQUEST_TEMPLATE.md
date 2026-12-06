## Summary
- What changed and why?

## Related Requirements / Issues
- `@req(CP-...)` or `#issue`

## Verification Checklist
- [ ] `cargo fmt --check`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo test`
- [ ] `cargo run -- bench --suite regression` (`60/60` preserved)
- [ ] `cargo run -- bench --suite dev`
- [ ] `cargo run -- verify .` and `cargo run -- check-proof .`
- [ ] Updated docs / examples / `CHANGELOG.md` if user-facing behavior changed
