//! Accent folding for the backlog `query` filter (SPEC-0032 §4.2.4).
//!
//! Lowercase, then map U+00C0–U+017F (Latin-1 Supplement letters and Latin
//! Extended-A) to ASCII base letters by the fixed table below. Every other character
//! is kept (after lowercasing). No Unicode-normalization crate is used.

/// Folding of U+00C0..=U+017F, indexed by `code point - 0xC0`. Upper and lower case
/// map to the same lowercase ASCII text; `×` and `÷` are kept.
const FOLD: [&str; 192] = [
    // U+00C0
    "a", "a", "a", "a", "a", "a", "ae", "c", "e", "e", "e", "e", "i", "i", "i", "i",
    // U+00D0
    "d", "n", "o", "o", "o", "o", "o", "\u{d7}", "o", "u", "u", "u", "u", "y", "th", "ss",
    // U+00E0
    "a", "a", "a", "a", "a", "a", "ae", "c", "e", "e", "e", "e", "i", "i", "i", "i",
    // U+00F0
    "d", "n", "o", "o", "o", "o", "o", "\u{f7}", "o", "u", "u", "u", "u", "y", "th", "y",
    // U+0100
    "a", "a", "a", "a", "a", "a", "c", "c", "c", "c", "c", "c", "c", "c", "d", "d",
    // U+0110
    "d", "d", "e", "e", "e", "e", "e", "e", "e", "e", "e", "e", "g", "g", "g", "g",
    // U+0120
    "g", "g", "g", "g", "h", "h", "h", "h", "i", "i", "i", "i", "i", "i", "i", "i",
    // U+0130
    "i", "i", "ij", "ij", "j", "j", "k", "k", "k", "l", "l", "l", "l", "l", "l", "l",
    // U+0140
    "l", "l", "l", "n", "n", "n", "n", "n", "n", "n", "n", "n", "o", "o", "o", "o",
    // U+0150
    "o", "o", "oe", "oe", "r", "r", "r", "r", "r", "r", "s", "s", "s", "s", "s", "s",
    // U+0160
    "s", "s", "t", "t", "t", "t", "t", "t", "u", "u", "u", "u", "u", "u", "u", "u",
    // U+0170
    "u", "u", "u", "u", "w", "w", "y", "y", "y", "z", "z", "z", "z", "z", "z", "s",
];

/// Folds `text` for case- and accent-insensitive substring search.
#[must_use]
pub fn fold_for_search(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    fold_into(text, &mut out);
    out
}

/// [`fold_for_search`] into a caller-owned buffer (cleared first), so a scan over many
/// rows reuses one allocation.
pub fn fold_into(text: &str, out: &mut String) {
    out.clear();
    if text.is_ascii() {
        out.extend(text.bytes().map(|b| char::from(b.to_ascii_lowercase())));
        return;
    }
    for c in text.chars() {
        let u = u32::from(c);
        if (0xc0..=0x17f).contains(&u) {
            // Every in-range character lowercases to an in-range character (or, for
            // U+0130, to `i` + U+0307); folding the original maps both cases alike.
            out.push_str(FOLD[(u - 0xc0) as usize]);
        } else if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else {
            // Lowercase first, then fold whatever lands in the table range (U+1E9E `ẞ`
            // lowercases to `ß`, U+212B `Å` to `å`), so folding is idempotent.
            for lower in c.to_lowercase() {
                let l = u32::from(lower);
                if (0xc0..=0x17f).contains(&l) {
                    out.push_str(FOLD[(l - 0xc0) as usize]);
                } else {
                    out.push(lower);
                }
            }
        }
    }
}
