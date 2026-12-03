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

_None yet. The first entry is a labeled `seeded-fault` (§6.9 seeded fallback)._
