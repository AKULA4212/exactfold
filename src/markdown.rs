//! CommonMark sections, including setext headings, through the next peer.
//! Heading-like text in fenced / indented code blocks is never indexed.
use crate::navigation::{Entry, Index};
use anyhow::{Result, ensure};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

pub(super) fn slug(s: &str) -> String {
    let name = s
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '_' | '-'))
        .collect::<String>();
    name.split_whitespace().collect::<Vec<_>>().join("-")
}

pub(super) fn index(map: &mut Index<'_>) -> Result<()> {
    let mut stack: Vec<(HeadingLevel, usize)> = Vec::new();
    let mut title = String::new();
    let mut current = None;
    for (event, range) in Parser::new(map.text).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                // The parser skips indentation, quote and list markers. Keep
                // them on the heading's line, outside the preceding section.
                let start = map.text[..range.start].rfind('\n').map_or(0, |i| i + 1);
                current = Some((level, start));
                title.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                let Some((level, start)) = current.take() else {
                    continue;
                };
                while stack.last().is_some_and(|(previous, _)| *previous >= level) {
                    let i = stack.pop().unwrap().1;
                    map.entries[i].end = start;
                }
                let kind = match level {
                    HeadingLevel::H1 => "#",
                    HeadingLevel::H2 => "##",
                    HeadingLevel::H3 => "###",
                    HeadingLevel::H4 => "####",
                    HeadingLevel::H5 => "#####",
                    HeadingLevel::H6 => "######",
                };
                let name = title.split_whitespace().collect::<Vec<_>>().join(" ");
                let name = if name.is_empty() {
                    "(untitled)".into()
                } else {
                    name
                };
                // Entity decoding can introduce control characters not present
                // in the source spelling. Never synthesize terminal controls.
                ensure!(
                    !name.chars().any(char::is_control),
                    "Invalid Markdown heading"
                );
                crate::input::validate(&name)?;
                stack.push((level, map.entries.len()));
                map.add(Entry {
                    name,
                    kind,
                    start,
                    end: map.text.len(),
                })?;
            }
            Event::Code(t) | Event::Text(t) if current.is_some() => title.push_str(&t),
            Event::HardBreak | Event::SoftBreak if current.is_some() => title.push(' '),
            _ => {}
        }
    }
    Ok(())
}
