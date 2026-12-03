# Property-Based Testing Counterexample Register

> Source: `SSOT-Kiroween.md` §6.9. Every counterexample found by Kiro IDE PBT, CI `proptest`, the host model, the Envoy differential or the backend differential is logged here, including seeded faults and oracle mutants (labeled as such). Entries are never deleted.

## Entry template

```text
PBT-CE-<nnn>
  property:     I-<id> + REQ-<id>
  origin:       organic | seeded-fault | oracle-mutant
  commit (bug): <sha>    seed: <u64>
  shrunk input: <escaped bytes>
  observed / expected
  fix commit:   <sha>
  found in:     Kiro IDE PBT | CI proptest | host-model | Envoy differential | backend differential
```

## Entries

Entries 001-003 come from deliberately wrong implementations that exist only in `crates/tokenizer/tests/mutants.rs`. None of them is an organic finding. They show that the differential properties reject these faults. Re-run with `cargo test -p tokenizer --test mutants -- --nocapture`; the seed and shrunk inputs are pinned there and the test fails if they change.

```text
PBT-CE-001
  property:     I-15/I-2B + REQ-B-01, REQ-TK-01 (candidate #1, backslash parity)
  origin:       seeded-fault   (label: seeded)
  commit (bug): n/a (test-local mutant `EscapeMode::PrevByteBackslash`; not in any src/ file; no commit yet)
  seed:         20261203
  shrunk input: {"limit":"1","a":"\\"}
                bytes: 7b 22 6c 69 6d 69 74 22 3a 22 31 22 2c 22 61 22 3a 22 5c 5c 22 7d
  observed:     mutant plans [] (it reads the closing quote of "\\" as escaped and loses the document structure)
  expected:     production plans [(9, 11)], i.e. the quotes around "1"
  fix commit:   n/a (the correct planner, `EscapeMode::Correct`, agrees with production on 1500 flat documents)
  found in:     CI proptest

PBT-CE-002
  property:     I-2B + REQ-B-01, REQ-TK-05 (minimal edit, exactly the two quote bytes)
  origin:       oracle-mutant
  commit (bug): n/a (test-local mutant: production spans shifted by one byte)
  seed:         20261203
  shrunk input: {"a":{},"limit":"9007199254740991"}<space>
                bytes: 7b 22 61 22 3a 7b 7d 2c 22 6c 69 6d 69 74 22 3a 22 39 30 30 37 31 39 39 32 35 34 37 34 30 39 39 31 22 7d 20
  observed:     compaction refuses the shifted spans (NotAQuote); without that guard the output would delete a digit and a brace
  expected:     output equals the input with only the two quote bytes removed
  fix commit:   n/a
  found in:     CI proptest

PBT-CE-003
  property:     I-3 + REQ-B-01 (candidate #6, stale content-length)
  origin:       oracle-mutant
  commit (bug): n/a (test-local mutant: forwards the original body length after the splice)
  seed:         20261203
  shrunk input: {"a":{},"limit":"9007199254740991"}<space>   (same bytes as PBT-CE-002)
  observed:     content-length 36, body length 34
  expected:     content-length == length_after_splice(36, spans) == 34
  fix commit:   n/a (`length_after_splice` is the correct helper)
  found in:     CI proptest
```

Not exercised here: candidates #9 (buffered-stream counter leak on RST_STREAM) and #10 (upstream response before end of stream). They need the wg-normalize host model and the Envoy differential; the tokenizer crate has no buffer gauge and no response path. The depth-wrap fault (#7) is covered by directed and property tests of the real counter, not by a mutant.
