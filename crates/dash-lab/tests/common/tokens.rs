//! What the small models are asked.
use crate::common::Weights;

pub const TOKENS: [u32; 24] = [
    1, 300, 17, 411, 98, 300, 275, 33, 509, 260, 120, 77, 300, 350, 42, 499, 270, 271, 305, 88,
    411, 98, 301, 460,
];

impl Weights {
    /// The prompt. With compressed weights a rounding that falls the other way
    /// spreads through these random models, so theirs is short.
    pub fn tokens(self) -> &'static [u32] {
        match self {
            Self::Full => &TOKENS,
            Self::Packed => &TOKENS[..8],
        }
    }
}
