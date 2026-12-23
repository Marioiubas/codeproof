//! Source maps, as far as coverage needs them: which line of the source each
//! part of a transformed text comes from.
//!
//! Loaders such as tsx rewrite a file as it is loaded, and V8 counts in the
//! text it was given. Node keeps the map next to the coverage
//! (`source-map-cache`).

use serde::Deserialize;
use std::collections::BTreeMap;

/// What Node's coverage keeps for a script that has a source map.
#[derive(Debug, Deserialize)]
pub(crate) struct Kept {
    /// The length of each line of the text that ran, in UTF-16 units.
    #[serde(rename = "lineLengths", default)]
    pub line_lengths: Option<Vec<usize>>,
    #[serde(default)]
    data: Option<Map>,
}

#[derive(Debug, Deserialize)]
struct Map {
    #[serde(default)]
    sources: Vec<Option<String>>,
    #[serde(default)]
    mappings: String,
}

/// A place in the text that ran, and the one in the source it is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Segment {
    offset: usize,
    row: usize,
    /// From 1.
    line: usize,
    column: usize,
}

/// The text that ran, by the places of the source.
#[derive(Debug)]
pub(crate) struct Mapped {
    /// In the order of the text that ran.
    segments: Vec<Segment>,
    /// Where each of its lines starts, and how long it is.
    rows: Vec<(usize, usize)>,
}

impl Mapped {
    /// Nothing of the source was left to run, as in a file of types.
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// The length of the text that ran.
    pub fn len(&self) -> usize {
        self.rows.last().map_or(0, |(start, len)| start + len)
    }

    /// The line of the source that the text at `offset` is from.
    pub fn line_at(&self, offset: usize) -> usize {
        let i = self.segments.partition_point(|s| s.offset <= offset);
        self.segments.get(i.saturating_sub(1)).map_or(1, |s| s.line)
    }

    /// Which of the source's first `count` lines ran, given what is known of
    /// each unit of the text that ran, and the parts of it that did not run.
    pub fn lines(
        &self,
        ran: &[Option<bool>],
        mut unrun: Vec<(usize, usize)>,
        count: usize,
    ) -> BTreeMap<usize, bool> {
        // A loader adds code of its own that names what it is about, such as
        // `__name(fee, "fee")` below a function: that this ran says nothing
        // of the function, which stands at the same place.
        let mut places: BTreeMap<(usize, usize), bool> = BTreeMap::new();
        for s in &self.segments {
            if let Some(run) = ran.get(s.offset).copied().flatten() {
                *places.entry((s.line, s.column)).or_insert(true) &= run;
            }
        }
        let mut own: BTreeMap<usize, bool> = BTreeMap::new();
        for ((line, _), run) in places {
            *own.entry(line).or_default() |= run;
        }
        // A map says nothing of the lines within one token: a template
        // string keeps its line breaks, and text in JSX does not.
        let mut within: BTreeMap<usize, bool> = BTreeMap::new();
        for (i, s) in self.segments.iter().enumerate() {
            let next = self.segments.get(i + 1);
            let last_row = next.map_or(self.rows.len(), |n| n.row);
            for row in s.row + 1..last_row {
                let line = s.line + (row - s.row);
                if line > count || next.is_some_and(|n| line >= n.line) {
                    break;
                }
                let Some((start, 1..)) = self.rows.get(row).copied() else {
                    continue;
                };
                match ran.get(start).copied().flatten() {
                    Some(false) => within.insert(line, false),
                    Some(true) if next.is_some() => within.insert(line, true),
                    _ => None,
                };
            }
        }
        unrun.sort_unstable_by_key(|(start, end)| (*start, std::cmp::Reverse(*end)));
        let mut done = 0;
        for (start, end) in unrun {
            if end <= done {
                continue;
            }
            done = end;
            let from = self.segments.partition_point(|s| s.offset < start);
            let to = self.segments.partition_point(|s| s.offset < end);
            let lines = || self.segments[from..to.max(from)].iter().map(|s| s.line);
            if let (Some(first), Some(last)) = (lines().min(), lines().max()) {
                within.extend((first..=last.min(count)).map(|l| (l, false)));
            }
        }
        within.extend(own);
        within
    }
}

/// The lengths of the lines of a text, as Node counts them.
fn line_lengths(units: &[u16]) -> Vec<usize> {
    units
        .split(|u| matches!(*u, 0x0a | 0x2028 | 0x2029))
        .map(<[u16]>::len)
        .collect()
}

impl Kept {
    /// Whether the text that ran is `units`, up to a comment added below it.
    pub fn is_of(&self, units: &[u16]) -> bool {
        let Some(ran) = &self.line_lengths else {
            return true;
        };
        let mut own = line_lengths(units);
        if own.last() == Some(&0) {
            own.pop();
        }
        ran.starts_with(&own)
    }

    /// The text that ran by the places of the file `name`; `None` when the
    /// map does not tell.
    pub fn mapped(&self, name: &str) -> Option<Mapped> {
        let (lengths, map) = (self.line_lengths.as_ref()?, self.data.as_ref()?);
        let mut rows = Vec::with_capacity(lengths.len());
        let mut at = 0usize;
        for l in lengths {
            rows.push((at, *l));
            at = at.checked_add(*l)?.checked_add(1)?;
        }
        // Longer than any program, so not one that ran.
        if at > 1 << 27 {
            return None;
        }
        let of = |i: usize| -> bool {
            let source = map.sources.get(i).and_then(|s| s.as_deref());
            source.is_some_and(|s| s.rsplit(['/', '\\']).next() == Some(name))
        };
        let mappings = decode(&map.mappings)?;
        let nothing_left = mappings.is_empty();
        let mut segments: Vec<Segment> = mappings
            .into_iter()
            .filter(|s| of(s.source))
            .filter_map(|s| {
                Some(Segment {
                    offset: rows.get(s.row)?.0.checked_add(s.column)?,
                    row: s.row,
                    line: s.line.checked_add(1)?,
                    column: s.source_column,
                })
            })
            .collect();
        segments.sort_by_key(|s| s.offset);
        // esbuild says again at the start of a line where the one before
        // was, which is not where the text on it is from.
        segments.dedup_by(|s, before| {
            s.row > before.row && (s.line, s.column) == (before.line, before.column)
        });
        (nothing_left || !segments.is_empty()).then_some(Mapped { segments, rows })
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Mapping {
    row: usize,
    column: usize,
    source: usize,
    line: usize,
    source_column: usize,
}

/// The `mappings` of a source map (version 3): for each line of the output,
/// segments of numbers relative to the ones before, in base 64.
fn decode(mappings: &str) -> Option<Vec<Mapping>> {
    let mut out = Vec::new();
    let (mut source, mut line, mut source_column) = (0i64, 0i64, 0i64);
    for (row, text) in mappings.split(';').enumerate() {
        let mut column = 0i64;
        for segment in text.split(',').filter(|s| !s.is_empty()) {
            let numbers = numbers(segment)?;
            column = column.checked_add(*numbers.first()?)?;
            // One of a single number is from no source.
            if let [_, s, l, c, ..] = numbers[..] {
                source = source.checked_add(s)?;
                line = line.checked_add(l)?;
                source_column = source_column.checked_add(c)?;
                out.push(Mapping {
                    row,
                    column: usize::try_from(column).ok()?,
                    source: usize::try_from(source).ok()?,
                    line: usize::try_from(line).ok()?,
                    source_column: usize::try_from(source_column).ok()?,
                });
            }
        }
    }
    Some(out)
}

fn numbers(segment: &str) -> Option<Vec<i64>> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut value, mut shift) = (0i64, 0u32);
    for b in segment.bytes() {
        let digit = DIGITS.iter().position(|d| *d == b)? as i64;
        if shift > 40 {
            return None;
        }
        value |= (digit & 31) << shift;
        if digit & 32 != 0 {
            shift += 5;
            continue;
        }
        // The lowest bit is the sign.
        out.push(if value & 1 == 1 {
            -(value >> 1)
        } else {
            value >> 1
        });
        (value, shift) = (0, 0);
    }
    (shift == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappings_are_relative_to_the_ones_before() {
        assert_eq!(numbers("AAgBC"), Some(vec![0, 0, 16, 1]));
        assert_eq!(numbers("D"), Some(vec![-1]));
        assert_eq!(numbers("g"), None);
        assert_eq!(numbers("!"), None);
        let at = |row, column, line| Mapping {
            row,
            column,
            source: 0,
            line,
            source_column: 0,
        };
        assert_eq!(
            decode("AAAA,CACA;;EADA,E"),
            Some(vec![at(0, 0, 0), at(0, 1, 1), at(2, 2, 0)])
        );
        assert_eq!(decode("AADA"), None, "before the first line");
    }

    #[test]
    fn a_text_with_a_comment_below_is_the_same() {
        let kept = |l: &[usize]| Kept {
            line_lengths: Some(l.to_vec()),
            data: None,
        };
        let text: Vec<u16> = "ab\nc\n".encode_utf16().collect();
        assert!(kept(&[2, 1, 0]).is_of(&text));
        assert!(kept(&[2, 1, 0, 30]).is_of(&text));
        assert!(!kept(&[3, 1, 0]).is_of(&text));
        assert!(!kept(&[2]).is_of(&text));
    }
}
