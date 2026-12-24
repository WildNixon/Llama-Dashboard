//! Tokens are words. The output depends on the prompt alone, so the same prompt always gives the same text.
use crate::reply::Token;
use serde_json::Value;

const WORDS: &[&str] = &[
    "the", "river", "lantern", "slowly", "turned", "a", "grey", "morning", "over", "stone", "and",
    "walked", "under", "quiet", "windows", "where", "rain", "had", "left", "small", "silver",
    "marks", "on", "every", "door", "she", "counted", "them", "twice", "before", "speaking",
    "again", "of", "winter", "letters", "in", "old", "drawers", "nobody", "opened",
];

pub fn hash(text: &str) -> u64 {
    mix(text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    }))
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^ (x >> 33)
}

/// Output word `n` for a prompt with this hash, and `n_probs` candidates of which the first is the word itself.
pub fn output(seed: u64, n: u64, n_probs: usize) -> Token {
    let h = mix(seed.wrapping_add(n.wrapping_mul(0x9e37_79b9_7f4a_7c15)));
    let first = (h % WORDS.len() as u64) as usize;
    let p = 0.30 + (h >> 32) as f64 / u32::MAX as f64 * 0.65;
    let mut others = Vec::new();
    let mut left = 1.0 - p;
    for k in 0..n_probs.min(WORDS.len()) {
        // Each further candidate takes 60% of what is left, so they always go down.
        let share = if k == 0 { p } else { left * 0.6 };
        if k > 0 {
            left -= share;
        }
        others.push((format!(" {}", WORDS[(first + k) % WORDS.len()]), share));
    }
    // With a low first p the second candidate could be larger; the greedy choice must stay on top.
    if others.len() > 1 && others[1].1 > others[0].1 {
        for other in others.iter_mut().skip(1) {
            other.1 *= 0.5;
        }
    }
    Token {
        text: format!(" {}", WORDS[first]),
        p,
        others,
    }
}

/// One token for each word of a text, one for each number of a list.
pub fn tokens(prompt: &Value) -> Vec<String> {
    match prompt {
        Value::String(text) => text.split_whitespace().map(String::from).collect(),
        Value::Array(items) => items.iter().flat_map(tokens).collect(),
        Value::Null => Vec::new(),
        other => vec![other.to_string()],
    }
}

/// The prompts of a request: a list that holds lists or texts is a batch.
pub fn prompts(prompt: &Value) -> Vec<Vec<String>> {
    match prompt {
        Value::Array(items) if items.iter().any(|i| i.is_array() || i.is_string()) => {
            // Texts and numbers mixed on one level are one prompt, as in llama-server.
            if items.iter().any(Value::is_number) {
                vec![tokens(prompt)]
            } else {
                items.iter().map(tokens).collect()
            }
        }
        _ => vec![tokens(prompt)],
    }
}

pub fn chat(messages: &Value) -> Vec<String> {
    let empty = Vec::new();
    messages
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .flat_map(|m| match &m["content"] {
            Value::Array(parts) => parts.iter().flat_map(|p| tokens(&p["text"])).collect(),
            text => tokens(text),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn output_is_repeatable_and_greedy() {
        for n in 0..500 {
            let a = output(hash("a prompt"), n, 5);
            assert_eq!(a.text, output(hash("a prompt"), n, 0).text);
            assert_eq!(a.others[0], (a.text.clone(), a.p));
            assert!(a.others.windows(2).all(|w| w[0].1 >= w[1].1), "{a:?}");
            assert!(a.others.iter().map(|o| o.1).sum::<f64>() <= 1.0 + 1e-9);
        }
    }

    #[test]
    fn batches_and_token_lists_are_told_apart() {
        assert_eq!(prompts(&json!("a b  c")).len(), 1);
        assert_eq!(prompts(&json!([1, 2, 3])), [["1", "2", "3"]]);
        assert_eq!(prompts(&json!(["a b", "c"])).len(), 2);
        assert_eq!(prompts(&json!([[1], [2, 3]]))[1], ["2", "3"]);
        assert_eq!(prompts(&json!(["a b", 7])), [["a", "b", "7"]]);
    }
}
