//! Fuzz target 1: the tokenizer alone. Any bytes, any chunking; no panic, no trap, same decision.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tokenizer::{plan, Config, IntRule, Tokenizer};

fn config(sel: u8) -> Config {
    let mut c = Config::new(16).expect("max_spans");
    match sel % 4 {
        0 => c.add_int("/limit", IntRule::default()).expect("pointer"),
        1 => {
            c.add_int("/limit", IntRule::default()).expect("pointer");
            c.add_int("/a/count", IntRule { min: 0, max: 1000, int64_exact: false }).expect("pointer");
        }
        2 => {
            c.add_int("/a/b/c", IntRule { min: i64::MIN, max: i64::MAX, int64_exact: true }).expect("pointer");
            c.add_bool("/flag").expect("pointer");
        }
        _ => c.add_int("/n/k1", IntRule::default()).expect("pointer"),
    }
    c
}

fuzz_target!(|data: &[u8]| {
    let Some((&sel, rest)) = data.split_first() else { return };
    let Some((&cut_a, body)) = rest.split_first() else { return };
    let c = config(sel);
    let whole = plan(&c, body);

    // two arbitrary cut points derived from the input itself
    let a = usize::from(cut_a) % (body.len() + 1);
    let b = (a + usize::from(sel) * 7) % (body.len() + 1);
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut t = Tokenizer::new(&c);
    t.feed(&body[..lo]);
    t.feed(&body[lo..hi]);
    t.feed(&body[hi..]);
    assert_eq!(t.finish(), whole, "chunking changed the decision");
});
