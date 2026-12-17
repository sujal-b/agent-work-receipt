## Summary

<!-- What changes, and why? Link related issues. -->

## Scope / product boundaries

- [ ] Notch-only surface respected (no new desktop UI surface).
- [ ] Read-only boundary respected (no permission approvals, form replies, or OpenCode data/config writes).
- [ ] Honest copy rules respected (no `Verified` / `Task completed` claims).
- [ ] No real user data or secrets added to code, fixtures, tests, or docs.

## Verification

- [ ] `npm run typecheck`
- [ ] `npm run lint`
- [ ] `npm run format:check`
- [ ] `npm test`
- [ ] `cargo fmt --manifest-path apps/daemon/Cargo.toml --check` and `cargo fmt --manifest-path apps/notch/Cargo.toml --check`
- [ ] `cargo clippy --manifest-path apps/daemon/Cargo.toml --all-targets --locked -- -D warnings` and `cargo clippy --manifest-path apps/notch/Cargo.toml --all-targets --locked -- -D warnings`
- [ ] `cargo test --manifest-path apps/daemon/Cargo.toml --locked` and `cargo test --manifest-path apps/notch/Cargo.toml --locked`
- [ ] Relevant Windows GUI/installer smokes run (list below), or explain why not.

## Notes for reviewers

<!-- Screenshots (sanitized), before/after behavior, doc updates, third-party notices updates -->
