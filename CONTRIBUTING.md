# Contributing to oxcel

Thanks for your interest in contributing to `oxcel`!

## Design Principles

- **Zero runtime bloat**: Keep runtime dependencies strictly minimal (`rb_sys` only; no `ActiveSupport` or `sorbet-runtime` requirement).
- **Flat memory & GC safety**: Streaming `.xlsx` reads and `constant_memory: true` writes must stay O(1) memory and pass `GC.stress = true`.
- **Clean Ruby ergonomics**: Favor idiomatic Ruby APIs (`Enumerable`, `close`/`closed?`, `Oxcel.configure`, readable `#inspect`) and zero-config Rails integration.
- **Types never drift**: Any new public class or method must be reflected in both `rbi/oxcel.rbi` and `sig/oxcel.rbs` (enforced by `test/types_test.rb`).

## Local Setup & Verification

```bash
bundle install
bundle exec rake test
cargo clippy --manifest-path ext/oxcel/Cargo.toml -- -D warnings
rbs -r date -r time -I sig validate
```

To reproduce the 100k-row isolated-subprocess RSS benchmark:

```bash
ROWS=100000 bundle exec ruby -Ilib bench/benchmark.rb
```

## Pull Request Checklist

- [ ] `bundle exec rake test` passes (including `test/types_test.rb`)
- [ ] `cargo clippy --manifest-path ext/oxcel/Cargo.toml -- -D warnings` passes with 0 warnings
- [ ] `rbs -r date -r time -I sig validate` passes
- [ ] Updated `rbi/oxcel.rbi` and `sig/oxcel.rbs` if any public API changed
- [ ] Updated `README.md` / `CHANGELOG.md` for user-facing changes
