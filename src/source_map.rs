//! Source maps, as far as coverage needs them: which line of the source each
//! part of a transformed text comes from.
//!
//! Loaders such as tsx rewrite a file as it is loaded, and V8 counts in the
//! text it was given. Node keeps the map next to the coverage
//! (`source-map-cache`).

use serde::Deserialize;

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

/// A place in the text that ran, and the line of the source it is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Segment {
    pub offset: usize,
    /// From 1.
    pub line: usize,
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

    /// The parts of the text that ran that are from the file `name`, in
    /// order; `None` when the map does not tell.
    pub fn segments(&self, name: &str) -> Option<Vec<Segment>> {
        let (lengths, map) = (self.line_lengths.as_ref()?, self.data.as_ref()?);
        let mut starts = Vec::with_capacity(lengths.len());
        let mut at = 0usize;
        for l in lengths {
            starts.push(at);
            at = at.checked_add(*l)?.checked_add(1)?;
        }
        let of = |i: usize| -> bool {
            let source = map.sources.get(i).and_then(|s| s.as_deref());
            source.is_some_and(|s| s.rsplit(['/', '\\']).next() == Some(name))
        };
        let mut out: Vec<Segment> = decode(&map.mappings)?
            .into_iter()
            .filter(|s| of(s.source))
            .filter_map(|s| {
                Some(Segment {
                    offset: starts.get(s.row)?.checked_add(s.column)?,
                    line: s.line.checked_add(1)?,
                })
            })
            .collect();
        out.sort_by_key(|s| s.offset);
        (!out.is_empty()).then_some(out)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Mapping {
    row: usize,
    column: usize,
    source: usize,
    line: usize,
}

/// The `mappings` of a source map (version 3): for each line of the output,
/// segments of numbers relative to the ones before, in base 64.
fn decode(mappings: &str) -> Option<Vec<Mapping>> {
    let mut out = Vec::new();
    let (mut source, mut line) = (0i64, 0i64);
    for (row, text) in mappings.split(';').enumerate() {
        let mut column = 0i64;
        for segment in text.split(',').filter(|s| !s.is_empty()) {
            let numbers = numbers(segment)?;
            column = column.checked_add(*numbers.first()?)?;
            // One of a single number is from no source.
            if let [_, s, l, ..] = numbers[..] {
                source = source.checked_add(s)?;
                line = line.checked_add(l)?;
                out.push(Mapping {
                    row,
                    column: usize::try_from(column).ok()?,
                    source: usize::try_from(source).ok()?,
                    line: usize::try_from(line).ok()?,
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
