//! The hand-written validator must agree with the canonical schema file on every document.
//! typify cannot generate if/then, so this is the check that the runtime validator is faithful.
mod common;

use common::*;
use graft_ir::validate;
use proptest::prelude::*;
use serde_json::Value;

const FIXTURES: [&str; 3] = [
    include_str!("../../../ops/.kiro/specs/grafts/demo-normalize.json"),
    include_str!("../../../ops/.kiro/specs/grafts/block-a1.json"),
    include_str!("../../../ops/.kiro/specs/grafts/refuse-clamp.json"),
];

#[test]
fn fixtures_agree() {
    for text in FIXTURES {
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(validate(&v).is_ok(), schema_says_valid(&v), "{text}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    #[test]
    fn validator_matches_schema(
        v in valid_value(),
        edits in prop::collection::vec((any::<usize>(), op_s()), 0..4),
    ) {
        let mut m = v;
        for (pick, op) in &edits {
            m = mutate(&m, *pick, op);
        }
        prop_assert_eq!(validate(&m).is_ok(), schema_says_valid(&m), "document: {}", m);
    }
}
