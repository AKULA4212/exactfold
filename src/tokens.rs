//! Count ordinary o200k_base text. No special-token expansion, networking,
//! resident worker, per-invocation vocabulary parsing or unsafe casts.
use crate::index::{SLOTS, hash};
use std::{cmp::Reverse, collections::BinaryHeap};
use unicode_general_category::{GeneralCategory::*, get_general_category};

static LOOKUP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/slots"));
static DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vocabulary"));
const NONE: u32 = u32::MAX;

#[inline]
fn rank(bytes: &[u8]) -> u32 {
    if bytes.len() > 128 {
        return NONE;
    }
    let mut i = hash(bytes);
    loop {
        let start = 4 * i;
        let n = u32::from_le_bytes(LOOKUP[start..start + 4].try_into().unwrap()) as usize;
        if n == 0 {
            return NONE;
        }
        if DATA[n] as usize == bytes.len() && &DATA[n + 4..n + 4 + bytes.len()] == bytes {
            return u32::from_le_bytes(DATA[n..n + 4].try_into().unwrap()) >> 8;
        }
        i = (i + 1) % SLOTS;
    }
}

const UPPER: u8 = 1;
const LOWER: u8 = 2;
const NUMBER: u8 = 4;
const PREFIX: u8 = 8;
const SPACE: u8 = 16;
const NL: u8 = 32;

#[inline]
fn category(c: char) -> u8 {
    if c.is_ascii() {
        return match c {
            'a'..='z' => LOWER,
            'A'..='Z' => UPPER,
            '0'..='9' => NUMBER,
            '\r' | '\n' => SPACE | NL,
            ' ' | '\t' | '\x0b' | '\x0c' => SPACE | PREFIX,
            _ => PREFIX,
        };
    }
    match get_general_category(c) {
        LowercaseLetter => LOWER,
        UppercaseLetter | TitlecaseLetter => UPPER,
        ModifierLetter | OtherLetter => LOWER | UPPER,
        NonspacingMark | SpacingMark | EnclosingMark => LOWER | UPPER | PREFIX,
        DecimalNumber | LetterNumber | OtherNumber => NUMBER,
        _ if c.is_whitespace() => SPACE | PREFIX,
        _ => PREFIX,
    }
}

fn contraction(tail: &str) -> usize {
    let Some(s) = tail.strip_prefix('\'') else {
        return 0;
    };
    if s.starts_with('ſ') {
        return 3;
    }
    match s.as_bytes() {
        [b's' | b'S' | b't' | b'T' | b'm' | b'M' | b'd' | b'D', ..] => 2,
        [b'r' | b'R' | b'v' | b'V', b'e' | b'E', ..] | [b'l' | b'L', b'l' | b'L', ..] => 3,
        _ => 0,
    }
}

/// The first two o200k alternatives share a greedy upper prefix. Some
/// categories can be both upper and lower. Retain the last position where
/// the first alternative could finish if the lower run is otherwise empty.
fn word(s: &str, offset: usize) -> usize {
    let mut i = offset;
    let mut last_lower = 0;
    for c in s[offset..].chars() {
        let k = category(c);
        if k & UPPER == 0 {
            break;
        }
        i += c.len_utf8();
        if k & LOWER != 0 {
            last_lower = i;
        }
    }
    let head = i;
    for c in s[head..].chars() {
        if category(c) & LOWER == 0 {
            break;
        }
        i += c.len_utf8();
    }
    if i == head && last_lower != 0 {
        i = last_lower;
    }
    if i == offset {
        return 0;
    }
    i + contraction(&s[i..])
}

fn piece_len(s: &str) -> usize {
    let c = s.chars().next().unwrap();
    let kind = category(c);
    if kind & NUMBER != 0 {
        return s
            .chars()
            .take(3)
            .take_while(|x| category(*x) & NUMBER != 0)
            .map(char::len_utf8)
            .sum();
    }
    if kind & PREFIX != 0 {
        let n = word(s, c.len_utf8());
        if n > 0 {
            return n;
        }
    }
    if kind & (LOWER | UPPER) != 0 {
        return word(s, 0);
    }
    let offset = usize::from(c == ' ');
    let mut n = offset;
    for x in s[offset..].chars() {
        if category(x) & (SPACE | PREFIX) != PREFIX {
            break;
        }
        n += x.len_utf8();
    }
    if n > offset {
        return n + s.as_bytes()[n..]
            .iter()
            .take_while(|&&v| matches!(v, b'\r' | b'\n' | b'/'))
            .count();
    }
    // Consume whitespace through the last newline. Without a newline,
    // leave the final space for the next word, except at end of input.
    let mut last_nl = 0;
    let mut end = 0;
    let mut prev = 0;
    for x in s.chars() {
        if !x.is_whitespace() {
            break;
        }
        prev = end;
        end += x.len_utf8();
        if matches!(x, '\r' | '\n') {
            last_nl = end;
        }
    }
    if last_nl > 0 {
        last_nl
    } else if end < s.len() && prev != 0 {
        prev
    } else {
        end
    }
}

/// Scan ASCII spans directly, also in mixed text. At an undecided
/// boundary involving a non-ASCII byte, restart the same piece using
/// Unicode categories. Never cut the string at a guessed byte offset.
#[inline]
fn next_piece<const ASCII: bool>(s: &str) -> usize {
    let b = s.as_bytes();
    let first = b[0];
    let unicode = |i| !ASCII && b.get(i).is_some_and(|v: &u8| !v.is_ascii());
    if !ASCII && !first.is_ascii() {
        return piece_len(s);
    }
    if first.is_ascii_digit() {
        let n = if !b.get(1).is_some_and(u8::is_ascii_digit) {
            1
        } else if b.get(2).is_some_and(u8::is_ascii_digit) {
            3
        } else {
            2
        };
        return if n < 3 && unicode(n) { piece_len(s) } else { n };
    }
    let word = if first.is_ascii_alphabetic() {
        0
    } else if !matches!(first, b'\r' | b'\n') && b.get(1).is_some_and(u8::is_ascii_alphabetic) {
        1
    } else {
        usize::MAX
    };
    if word != usize::MAX {
        let mut i = word;
        while b.get(i).is_some_and(u8::is_ascii_uppercase) {
            i += 1;
        }
        while b.get(i).is_some_and(u8::is_ascii_lowercase) {
            i += 1;
        }
        if unicode(i) {
            return piece_len(s);
        }
        return i + contraction(&s[i..]);
    }
    let space = |v: &u8| matches!(v, b' ' | b'\t'..=b'\r');
    let start = usize::from(first == b' ');
    let mut i = start;
    while b
        .get(i)
        .is_some_and(|v| (ASCII || v.is_ascii()) && !space(v) && !v.is_ascii_alphanumeric())
    {
        i += 1;
    }
    if unicode(i) {
        return piece_len(s);
    }
    if i > start {
        while matches!(b.get(i), Some(b'\r' | b'\n' | b'/')) {
            i += 1;
        }
        return i;
    }
    let mut end = 0;
    let mut nl = 0;
    while b.get(end).is_some_and(space) {
        end += 1;
        if matches!(b[end - 1], b'\r' | b'\n') {
            nl = end;
        }
    }
    if unicode(end) {
        return piece_len(s);
    }
    if nl > 0 {
        nl
    } else if end > 1 && end < b.len() {
        end - 1
    } else {
        end
    }
}

/// A local table is faster for short pieces than maintaining a heap.
fn short(p: &[u8]) -> usize {
    let mut positions = [0u8; 65];
    let mut costs = [NONE; 64];
    let mut n = p.len();
    for (i, pos) in positions.iter_mut().enumerate().take(n + 1) {
        *pos = i as u8;
    }
    for i in 0..n - 1 {
        costs[i] = rank(&p[i..i + 2]);
    }
    loop {
        let mut min = NONE;
        let mut k = 0;
        for (i, &r) in costs.iter().enumerate().take(n - 1) {
            if r < min {
                min = r;
                k = i;
            }
        }
        if min == NONE {
            return n;
        }
        positions.copy_within(k + 2..=n, k + 1);
        costs.copy_within(k + 1..n, k);
        n -= 1;
        if k > 0 {
            costs[k - 1] = rank(&p[positions[k - 1] as usize..positions[k + 1] as usize]);
        }
        if k + 1 < n {
            costs[k] = rank(&p[positions[k] as usize..positions[k + 2] as usize]);
        }
    }
}

// Long pieces can arise in minified text or whitespace. Only the two
// neighbouring pairs need rescheduling after each merge.
fn long(p: &[u8]) -> usize {
    let n = p.len() as u32;
    let mut prev: Vec<u32> = (0..=n).map(|i| i.wrapping_sub(1)).collect();
    let mut next: Vec<u32> = (1..=n + 1).collect();
    let mut heap = BinaryHeap::new();
    let push = |heap: &mut BinaryHeap<_>, i: u32, j: u32| {
        let r = rank(&p[i as usize..j as usize]);
        if r != NONE {
            heap.push(Reverse((r, i, j)));
        }
    };
    for i in 0..n - 1 {
        push(&mut heap, i, i + 2);
    }
    let mut size = p.len();
    while let Some(Reverse((_, start, stop))) = heap.pop() {
        let mid = next[start as usize];
        if mid >= n || next[mid as usize] != stop {
            continue;
        }
        next[start as usize] = stop;
        next[mid as usize] = NONE;
        prev[stop as usize] = start;
        size -= 1;
        let before = prev[start as usize];
        if before != NONE {
            push(&mut heap, before, stop);
        }
        if stop < n {
            push(&mut heap, start, next[stop as usize]);
        }
    }
    size
}

#[inline]
fn count_piece(p: &[u8]) -> usize {
    if p.len() == 1 || rank(p) != NONE {
        1
    } else if p.len() <= 64 {
        short(p)
    } else {
        long(p)
    }
}

pub fn count(text: &str) -> usize {
    scan::<false>(text, usize::MAX)
}

/// Stop at an already-tokenized piece boundary. Future pieces cannot merge
/// with it, so a partially counted candidate can be rejected without guessing.
pub(crate) fn exceeds(text: &str, limit: usize) -> bool {
    scan::<true>(text, limit) > limit
}
/// Return the exact count or stop as soon as the token cap is exceeded.
pub fn within(text: &str, limit: usize) -> Option<usize> {
    let n = scan::<true>(text, limit);
    (n <= limit).then_some(n)
}

fn scan<const LIMITED: bool>(text: &str, limit: usize) -> usize {
    if text.is_ascii() {
        pieces::<LIMITED, true>(text, limit)
    } else {
        pieces::<LIMITED, false>(text, limit)
    }
}
fn pieces<const LIMITED: bool, const ASCII: bool>(mut text: &str, limit: usize) -> usize {
    let mut result = 0;
    let mut cache = (text.len() >= 1024).then(|| vec![(&[][..], 0); 2048]);
    while !text.is_empty() {
        let len = next_piece::<ASCII>(text);
        debug_assert_ne!(len, 0);
        let p = &text.as_bytes()[..len];
        result += if len <= 1 || (len <= 3 && p.iter().all(u8::is_ascii_digit)) {
            1
        } else if let Some(table) = cache.as_mut().filter(|_| len <= 128) {
            let item = &mut table[hash(p) % 2048];
            if item.0 != p {
                *item = (p, count_piece(p));
            }
            item.1
        } else {
            count_piece(p)
        };
        if LIMITED && result > limit {
            return result;
        }
        text = &text[len..];
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_ascii_scan_keeps_the_same_piece_boundaries() {
        fn compare(s: &str) {
            let mut rest = s;
            while !rest.is_empty() {
                let n = piece_len(rest);
                assert!(n > 0);
                assert_eq!(next_piece::<true>(rest), n, "{:?}", rest.as_bytes());
                rest = &rest[n..];
            }
        }
        for i in 0u8..=127 {
            for j in 0u8..=127 {
                let raw = [i, j, b'A', b'b', b'\'', b's', b'\n', b'/', b' ', i, j];
                compare(std::str::from_utf8(&raw).unwrap());
            }
        }
        let mut rand = 54_u32;
        for _ in 0..2500 {
            let s = (0..135)
                .map(|_| {
                    rand = rand.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    char::from((rand >> 25) as u8)
                })
                .collect::<String>();
            compare(&s);
        }
    }
    #[test]
    fn mixed_ascii_shortcuts_match_unicode_piece_by_piece() {
        fn compare(mut s: &str) {
            while !s.is_empty() {
                let n = piece_len(s);
                assert!(n > 0);
                assert_eq!(next_piece::<false>(s), n, "{s:?}");
                s = &s[n..];
            }
        }
        let symbols = [
            'Я',
            'ё',
            '²',
            '٢',
            'Ⅶ',
            'ſ',
            '中',
            '\u{301}',
            '\u{903}',
            '\u{20dd}',
            '🧑',
            '\u{200d}',
            '—',
            '¡',
            '\u{a0}',
            '\u{2028}',
            '\u{3000}',
            '\u{10ffff}',
        ];
        for b in 0u8..=127 {
            for c in symbols {
                for prefix in ["", "AA", "ab", "12", " ", ";\n", "\t", "Hey'"] {
                    compare(&format!(
                        "{prefix}{}{c}Ab's\n/ \r\nПривет٢{c}",
                        char::from(b)
                    ));
                }
            }
        }
        for left in [
            "a", "AAA", "123", "12", "'s", ". ", " !", "  ", "\t", "\r\n/",
        ] {
            for middle in symbols {
                for right in symbols {
                    compare(&format!("{left}{middle}{right}ASCIImixed'ſ"));
                }
            }
        }
    }

    #[test]
    fn early_rejection_has_exact_boundaries() {
        for s in [
            "".into(),
            "a".into(),
            "🙂 Hello, world!\r\n".into(),
            "電車Привет! 12345 !!\n".repeat(335),
            "–…🚗".repeat(4096),
            "  \t\n".repeat(1245),
            " ab-cd ".repeat(790),
        ] {
            let n = count(&s);
            for k in [
                0,
                1,
                2,
                64,
                80,
                400,
                n.saturating_sub(1),
                n,
                n + 1,
                usize::MAX,
            ] {
                assert_eq!(within(&s, k), (n <= k).then_some(n));
                assert_eq!(exceeds(&s, k), n > k);
            }
        }
    }
}
