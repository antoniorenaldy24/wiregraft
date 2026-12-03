//! Fuzz target 2: planner plus compaction. Any bytes: spans are quote bytes in order, the splice
//! removes exactly them, the length helper is right, and splicing twice changes nothing.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tokenizer::{compact_in_place, length_after_splice, plan, Config, IntRule, Outcome};

fuzz_target!(|data: &[u8]| {
    let mut c = Config::new(4).expect("max_spans");
    c.add_int("/limit", IntRule::default()).expect("pointer");
    c.add_int("/a/count", IntRule::default()).expect("pointer");
    c.add_bool("/flag").expect("pointer");

    let d = plan(&c, data);
    let spans = d.splice_spans();
    if d.outcome != Outcome::Splice {
        assert!(spans.is_empty());
        return;
    }
    let mut last_end: Option<usize> = None;
    for &(open, close) in spans {
        assert!(open < close && close < data.len());
        assert_eq!(data[open], b'"');
        assert_eq!(data[close], b'"');
        if let Some(e) = last_end {
            assert!(open > e, "spans must ascend");
        }
        last_end = Some(close);
    }
    let mut buf = data.to_vec();
    let n = compact_in_place(&mut buf, spans).expect("planned spans are always applicable");
    assert_eq!(n, length_after_splice(data.len(), spans));
    buf.truncate(n);
    let again = plan(&c, &buf);
    assert!(again.spans.is_empty(), "a spliced body must not splice again");
});
