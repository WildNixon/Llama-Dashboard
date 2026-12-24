//! The old page compares these words, so they must not change.
#[test]
fn phase_words_are_the_old_ones() {
    use dash_types::Phase::*;
    let w: Vec<String> = [Stopped, Starting, Running, Stopping, Crashed]
        .iter()
        .map(|p| serde_json::to_string(p).unwrap())
        .collect();
    assert_eq!(
        w.join(","),
        r#""stopped","starting","running","stopping","crashed""#
    );
}

#[test]
fn a_call_written_before_tokens_known_has_real_counts() {
    let read = |t: &str| serde_json::from_str::<dash_types::Call>(t).unwrap();
    assert!(read(r#"{"model":"m","out_tokens":5}"#).tokens_known);
    assert!(!read(r#"{"model":"m","tokens_known":false}"#).tokens_known);
}
