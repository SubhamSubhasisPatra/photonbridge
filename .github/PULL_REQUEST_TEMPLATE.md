## Summary

Describe the change and why it is needed.

## Related Issues

Closes # (if applicable)

## Category

- [ ] Bug fix
- [ ] New feature
- [ ] Protocol / codec change
- [ ] Tests / benchmarks
- [ ] Documentation
- [ ] Build / CI / maintenance

## Checklist

- [ ] `cargo test --workspace --release` passes
- [ ] `cargo fmt --all -- --check` is clean for touched Rust files
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` passes
- [ ] If `apps/cli-transmitter` changed: `(cd apps/cli-transmitter && cargo test --release --locked)` passes
- [ ] If `apps/cli-ports` changed: `scripts/test-cli-ports.sh` confirms bit-for-bit parity across all 5 languages
- [ ] Any performance numbers are strictly labeled (*arithmetic*, *simulated*, *measured on host*, or *measured on hardware*)
- [ ] Integrity checks (SHA-256, CRC-32, Reed-Solomon) remain strict / fail-closed
- [ ] Documentation updated if behavior, profiles, or CLI flags changed
- [ ] Confirmed no secrets, credentials, personal paths, or generated artifacts are included

## Verification Details

Paste relevant test output or notes.
