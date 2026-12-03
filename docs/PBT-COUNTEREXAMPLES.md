# Property-Based Testing Counterexample Register

> Source: `SSOT-Kiroween.md` Â§6.9. Every counterexample found by Kiro IDE PBT, CI `proptest`, the host model, the Envoy differential or the backend differential is logged here, including seeded faults and oracle mutants (labeled as such). Entries are never deleted.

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

Entries 004 and 005 come from the `wg-normalize` host model (`crates/wg-normalize/tests/pbt.rs`).

```text
PBT-CE-004
  property:     I-15 + REQ-O-02, REQ-N-07 (OBSERVE and ENFORCE reach the same decision)
  origin:       organic
  commit (bug): n/a (found before the first commit of crates/wg-normalize)
  seed:         n/a (proptest default seed; shrunk by proptest)
  shrunk input: body = [] (empty), cuts = [], any BodySize; request ends on the HEADERS frame
  observed:     OBSERVE counted wg.decisions = 1, ENFORCE counted 0
  expected:     both modes count the empty-body decision, so counters match across modes
  fix commit:   n/a (ENFORCE now bumps wg.decisions when the request ends at the headers frame;
                directed regression in tests/enforce.rs::empty_bodies_are_left_alone)
  found in:     host-model

PBT-CE-005
  property:     I-16 + REQ-S-01 (buffered-stream gauge returns to its prior value on every termination)
  origin:       oracle-mutant
  commit (bug): n/a (temporary mutant: `finalize` without `release_slot`; reverted, not committed)
  seed:         n/a
  shrunk input: any buffering stream that ends by RST_STREAM / trap / local reply before end_of_stream
  observed:     wg.buffered_streams stays above 0 and the root's slot count stays above 0
  expected:     0 after every termination path (PBT candidate #9)
  fix commit:   n/a (mutant removed)
  found in:     host-model (tests/pbt.rs single_stream_any_termination and interleaved_streams_under_caps;
                tests/buffers_and_expiry.rs directed cases)
```

Coverage notes. Candidate #9 (buffered-stream counter leak on RST_STREAM) is exercised by the wg-normalize host model (PBT-CE-005 shows the properties catch it). Candidate #10 (upstream response before end of stream) is exercised for OBSERVE correlation in the host model (undetermined); the Envoy-level differential for both (GO-14 S12, S15) has not been run. The tokenizer crate itself has neither a buffer gauge nor a response path. The depth-wrap fault (#7) is covered by directed and property tests of the real counter, not by a mutant.
