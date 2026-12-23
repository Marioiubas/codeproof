//! JSON values that keep numbers a 64-bit float would round.
//!
//! `serde_json` holds an integer above `u64::MAX`, or a fraction with more
//! than 17 significant digits, as the nearest `f64`, so two different
//! numbers compare equal and a wrong answer scores as right (1.0.0-rc.5
//! audit). Such a number is kept here by its digits instead.

use serde_json::Value;

const KEY: &str = "$codeproof:number";
/// The most significant digits any program writes for an `f64`.
const FLOAT_DIGITS: usize = 17;

/// Parses JSON as `serde_json` does, but for the numbers it would round.
pub(super) fn parse(text: &str) -> serde_json::Result<Value> {
    let v: Value = serde_json::from_str(text)?;
    match keep_digits(text) {
        Some(kept) => serde_json::from_str(&kept),
        None => Ok(v),
    }
}

/// `text`, which is valid JSON, with each number that would be rounded
/// replaced by its digits. None without any.
fn keep_digits(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut out = String::new();
    let (mut i, mut done) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'-' | b'0'..=b'9' => {
                let from = i;
                while i < b.len() && matches!(b[i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                {
                    i += 1;
                }
                let number = &text[from..i];
                if rounded(number) {
                    let canonical = Decimal::of(number)?.to_string();
                    out.push_str(&text[done..from]);
                    out.push_str(&format!("{{\"{KEY}\":\"{canonical}\"}}"));
                    done = i;
                }
            }
            _ => i += 1,
        }
    }
    (done > 0).then(|| out + &text[done..])
}

fn rounded(number: &str) -> bool {
    number.parse::<i64>().is_err()
        && number.parse::<u64>().is_err()
        && Decimal::of(number).is_some_and(|d| d.digits.len() > FLOAT_DIGITS)
}

/// The digits of a number that [`parse`] kept.
pub(super) fn digits(v: &Value) -> Option<&str> {
    let o = v.as_object().filter(|o| o.len() == 1)?;
    o.get(KEY)?.as_str()
}

/// A decimal number: `digits` times ten to the `exponent`, with no zero at
/// either end of the digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Decimal {
    negative: bool,
    digits: String,
    exponent: i64,
}

impl std::fmt::Display for Decimal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sign = if self.negative { "-" } else { "" };
        let digits = if self.digits.is_empty() {
            "0"
        } else {
            &self.digits
        };
        match self.exponent {
            0 => write!(f, "{sign}{digits}"),
            e => write!(f, "{sign}{digits}e{e}"),
        }
    }
}

impl Decimal {
    pub(super) fn of(number: &str) -> Option<Self> {
        let (negative, rest) = match number.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, number.strip_prefix('+').unwrap_or(number)),
        };
        let (mantissa, exponent) = match rest.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i64>().ok()?),
            None => (rest, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let all = format!("{whole}{fraction}");
        if all.is_empty() || !all.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let digits = all.trim_end_matches('0');
        let dropped = all.len() - digits.len();
        let digits = digits.trim_start_matches('0').to_string();
        let zero = digits.is_empty();
        Some(Self {
            negative: negative && !zero,
            digits,
            exponent: if zero {
                0
            } else {
                exponent
                    .checked_sub(fraction.len() as i64)?
                    .checked_add(dropped as i64)?
            },
        })
    }

    /// The number as an integer, if it is one of up to 38 digits.
    fn integer(&self) -> Option<i128> {
        let zeros = u32::try_from(self.exponent).ok()?;
        let n = format!("0{}", self.digits).parse::<i128>().ok()?;
        let n = n.checked_mul(10i128.checked_pow(zeros)?)?;
        Some(if self.negative { -n } else { n })
    }
}

/// Whether the numbers written `a` and `b` are within `tolerance`.
/// Integers are subtracted as such: 2^53 and 2^53 + 1 are the same `f64`.
pub(super) fn within(a: &str, b: &str, tolerance: f64) -> bool {
    let (x, y) = (Decimal::of(a), Decimal::of(b));
    if let (Some(x), Some(y)) = (&x, &y)
        && let (Some(m), Some(n)) = (x.integer(), y.integer())
        && let Some(d) = m.checked_sub(n)
    {
        return d.unsigned_abs() as f64 <= tolerance;
    }
    let (Ok(m), Ok(n)) = (a.parse::<f64>(), b.parse::<f64>()) else {
        return false;
    };
    // Too long for either: without a tolerance the digits have to agree.
    let long = |d: &Option<Decimal>| d.as_ref().is_some_and(|d| d.digits.len() > FLOAT_DIGITS);
    if tolerance == 0.0 && long(&x) && long(&y) && x != y {
        return false;
    }
    (m - n).abs() <= tolerance
}
