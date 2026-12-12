# Contributing to oxcel

Thanks for your interest in contributing to `oxcel`!

## Design Principles

- **Zero runtime bloat**: Keep runtime dependencies strictly minimal (`rb_sys` only; no `ActiveSupport` or `sorbet-runtime` requirement).
- **Flat memory & GC safety**: `constant_memory: true` writes must stay O(1) in row count, streaming `.xlsx` reads must stay O(1) per row (bounded only by unique shared strings when an SST is present), and both must pass `GC.stress = true`.
- **Clean Ruby ergonomics**: Favor idiomatic Ruby APIs (`Enumerable`, `close`/`closed?`, `Oxcel.configure`, readable `#inspect`) and zero-config Rails integration.
- **Types never drift**: Any new public class or method must be reflected in both `rbi/oxcel.rbi` and `sig/oxcel.rbs` (enforced by `test/types_test.rb`).

## Structural Engineering Principles

1. **Single source of truth for value semantics**: Keep precision, truncation, invalid-char, and formula-escape rules in one shared layer (`oxcel-core`), never duplicated across Writer and Template.
2. **Cross-API equivalence**: APIs with the same purpose (`Writer` vs `Template`, `read` vs `each_row`, `constant_memory: true` vs `false`, `import` vs `each_valid_row`, `Exporter` vs `fast_pluck`) must produce semantically identical results.
3. **No silent data loss**: Never silently drop precision (`> 2^53` integers), duplicate headers, missing target sheets, or truncated strings when strict checks are requested.
4. **Verify optimizations against baselines**: Every fast path (`fast_pluck`, streaming, constant memory) is differentially verified against the baseline path.
5. **Promote every bug into a class-level invariant test**: Never stop at a 1-case regression test; add a property/invariant test that catches the entire class of bug.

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
