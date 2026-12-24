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
