//! Shared slicing for immutable CLI snapshots and stateless project reads.
use anyhow::{Context, Result, bail, ensure};
use exactfold::input::color_boundary;

const BAD: &str = "Use 1-based FIRST:LAST within the text.";

pub(super) fn endpoints(range: &str) -> Result<(usize, usize)> {
    let (a, b) = range.split_once(':').context(BAD)?;
    let parse = |word: &str| -> Result<usize> {
        ensure!(
            !word.starts_with('0') && word.bytes().all(|c| c.is_ascii_digit()),
            BAD
        );
        word.parse().context(BAD)
    };
    let (first, last) = (parse(a)?, parse(b)?);
    ensure!(first <= last, BAD);
    Ok((first, last))
}

/// Both endpoints must exist, even for an unterminated final line.
pub(super) fn exact<'a>(s: &'a str, range: &str, by_line: bool) -> Result<&'a str> {
    let (first, last) = endpoints(range)?;
    ensure!(last <= s.len(), BAD);
    if by_line {
        let mut offset = 0;
        let mut start = 0;
        for (i, row) in s.split_inclusive('\n').enumerate() {
            if i + 1 == first {
                start = offset;
            }
            offset += row.len();
            if i + 1 == last {
                return Ok(&s[start..offset]);
            }
        }
        bail!(BAD)
    }
    let indices = &mut s.char_indices();
    let (start, c) = indices.nth(first - 1).context(BAD)?;
    let (at, tail) = if last == first {
        (start, c)
    } else {
        indices.nth(last - first - 1).context(BAD)?
    };
    let end = at + tail.len_utf8();
    ensure!(
        color_boundary(s, start) && color_boundary(s, end),
        "Range splits a terminal color code. Adjust the range or use plain text."
    );
    Ok(&s[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_endpoints_match_all_subranges() {
        for s in [
            "",
            "\n",
            "a",
            "\r\n",
            "a\n\nб\r\n🥁",
            "\u{301} x \n",
            "a首e\u{301}\r\n\n!\r",
        ] {
            for by_line in [true, false] {
                let pieces: Vec<String> = if by_line {
                    s.split_inclusive('\n').map(str::to_string).collect()
                } else {
                    s.chars().map(|c| c.to_string()).collect()
                };
                for i in 0..=pieces.len() + 1 {
                    for j in 0..=pieces.len() + 1 {
                        let found = exact(s, &format!("{i}:{j}"), by_line);
                        if 1 <= i && i <= j && j <= pieces.len() {
                            assert_eq!(found.unwrap(), pieces[i - 1..j].concat());
                        } else {
                            assert!(found.is_err());
                        }
                    }
                }
            }
        }
        for r in [
            "",
            ":",
            "1:",
            "1:2:3",
            "01:1",
            "1:02",
            "0:0",
            "-1:2",
            "1:18446744073709551616",
        ] {
            assert!(exact("sample", r, false).is_err());
        }
    }
}
