//! Golden IR fixtures under ops/.kiro/specs/grafts/ (task 9; GO-4, GO-11).
mod common;

use common::*;
use graft_ir::{behavior_sentence, canonicalize, load, semantic_ir_sha256, tier_bytes, JsonType, StaticSchema, Tier, TierContext};

const NORMALIZE: &str = include_str!("../../../ops/.kiro/specs/grafts/demo-normalize.json");
const BLOCK_A1: &str = include_str!("../../../ops/.kiro/specs/grafts/block-a1.json");
const REFUSE_CLAMP: &str = include_str!("../../../ops/.kiro/specs/grafts/refuse-clamp.json");

fn items_schema() -> StaticSchema {
    let mut s = StaticSchema::new();
    s.insert("POST", "/api/v1/items", "/limit", JsonType::Integer);
    s
}

fn tier_of_text(text: &str, schema: &StaticSchema) -> Tier {
    let reg = registry();
    tier_bytes(text.as_bytes(), &TierContext { schema, amendments: &reg })
}

#[test]
fn demo_normalize_is_normalize() {
    assert_eq!(tier_of_text(NORMALIZE, &items_schema()), Tier::Normalize);
    // without the declared integer field the same IR is REFUSE
    assert_eq!(tier_of_text(NORMALIZE, &StaticSchema::new()), Tier::Refuse);
}

#[test]
fn block_a1_is_block_without_any_oracle() {
    assert_eq!(tier_of_text(BLOCK_A1, &StaticSchema::new()), Tier::Block);
}

#[test]
fn clamp_is_refuse() {
    // the clamp IR does not even load: no table row, no schema row
    assert_eq!(load(REFUSE_CLAMP.as_bytes()).unwrap_err().code(), "IR_SCHEMA");
    assert_eq!(tier_of_text(REFUSE_CLAMP, &items_schema()), Tier::Refuse);
}

#[test]
fn fixtures_are_canonicalizable_and_stable() {
    for text in [NORMALIZE, BLOCK_A1] {
        let c = canonicalize(text.as_bytes()).unwrap();
        assert_eq!(canonicalize(&c).unwrap(), c);
        let ir = load(text.as_bytes()).unwrap();
        assert_eq!(semantic_ir_sha256(&ir).unwrap().len(), 64);
        assert!(behavior_sentence(&ir).starts_with("On POST \"/api/v1/items\""));
    }
    assert_eq!(
        semantic_ir_sha256(&load(NORMALIZE.as_bytes()).unwrap()).unwrap(),
        "45f68f04f61c8da482a501ab20a12739b48c2a23b07c3ac1a369f0c6ce2da365"
    );
}

#[test]
fn fixtures_use_distinct_graft_ids() {
    let ids: Vec<String> = [NORMALIZE, BLOCK_A1, REFUSE_CLAMP]
        .iter()
        .map(|t| serde_json::from_str::<serde_json::Value>(t).unwrap()["graft_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2]);
}
