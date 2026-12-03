# Fuzz targets (task 9)

Targets: `tokenizer` (chunking invariance, no panics) and `planner` (spans, compaction, idempotence).
Required budget: at least 2 CPU-hours per target, panic gate clean, recorded honestly in the interpreter certificate (`min_fuzz_cpu_hours`).

**Status: written, not yet run.** `cargo-fuzz` needs a nightly toolchain and a sanitizer-capable platform
(Linux or WSL; the MSVC host build is not supported). No fuzzing hours have been recorded.

```sh
cargo install cargo-fuzz
cd crates/tokenizer
cargo +nightly fuzz run tokenizer -- -max_total_time=7200   # 2 h
cargo +nightly fuzz run planner   -- -max_total_time=7200   # 2 h
```

Seed corpus ideas: the directed documents in `tests/directed.rs` and `tests/differential.rs`.
