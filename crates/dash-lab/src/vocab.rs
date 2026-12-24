//! Readable text for token numbers, from the token list inside the file.

use candle_core::quantized::gguf_file::Value;

use crate::gguf::GgufFile;

pub struct Vocab {
    tokens: Vec<String>,
}

impl Vocab {
    pub fn read(file: &GgufFile) -> Self {
        let byte_level = file.text("tokenizer.ggml.model") == Some("gpt2");
        let tokens = match file.content.metadata.get("tokenizer.ggml.tokens") {
            Some(Value::Array(list)) => list
                .iter()
                .map(|v| match v {
                    Value::String(s) if byte_level => from_byte_level(s),
                    Value::String(s) => from_sentencepiece(s),
                    _ => String::new(),
                })
                .collect(),
            _ => Vec::new(),
        };
        Self { tokens }
    }

    /// The token's text, or its number when the file has no text for it.
    pub fn text(&self, token: u32) -> String {
        match self.tokens.get(token as usize) {
            Some(text) if !text.is_empty() => text.clone(),
            _ => format!("#{token}"),
        }
    }
}

fn from_sentencepiece(token: &str) -> String {
    let byte = token
        .strip_prefix("<0x")
        .and_then(|t| t.strip_suffix('>'))
        .and_then(|hex| u8::from_str_radix(hex, 16).ok());
    match byte {
        Some(b) if b.is_ascii() => (b as char).to_string(),
        // Part of a longer character: the name says more than a broken letter.
        Some(_) => token.to_string(),
        None => token.replace('\u{2581}', " "),
    }
}

/// Undoes GPT-2's spelling, which writes every byte as a visible character.
fn from_byte_level(token: &str) -> String {
    let mut bytes = Vec::with_capacity(token.len());
    for c in token.chars() {
        match byte_of(c) {
            Some(b) => bytes.push(b),
            None => return token.to_string(),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn byte_of(c: char) -> Option<u8> {
    let code = c as u32;
    match code {
        0x21..=0x7e | 0xa1..=0xac | 0xae..=0xff => Some(code as u8),
        // The bytes without a visible character of their own, in order, from 256 on.
        0x100..=0x120 => Some((code - 0x100) as u8),
        0x121..=0x142 => Some((code - 0x121 + 0x7f) as u8),
        0x143 => Some(0xad),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_level_text_reads_as_written() {
        assert_eq!(from_byte_level("\u{120}caf\u{c3}\u{a9}"), " caf\u{e9}");
        assert_eq!(from_byte_level("\u{10a}"), "\n");
        assert_eq!(
            from_byte_level("<\u{ff5c}end\u{ff5c}>"),
            "<\u{ff5c}end\u{ff5c}>"
        );
    }

    #[test]
    fn every_byte_has_one_character() {
        let mut seen = [0; 256];
        for code in 0..0x200 {
            if let Some(b) = char::from_u32(code).and_then(byte_of) {
                seen[b as usize] += 1;
            }
        }
        assert_eq!(seen, [1; 256]);
    }

    #[test]
    fn sentencepiece_text_reads_as_written() {
        assert_eq!(from_sentencepiece("\u{2581}the"), " the");
        assert_eq!(from_sentencepiece("<0x0A>"), "\n");
        assert_eq!(from_sentencepiece("<0xE2>"), "<0xE2>");
        assert_eq!(from_sentencepiece("<s>"), "<s>");
    }
}
