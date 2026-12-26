//! The numbers a user sets a bar with, and what each kind of them can be.
//!
//! The rule: a share, a confidence level, a tolerance or the like that is read
//! from the command line, agent contracts, a policy or `codeproof.toml` is
//! checked here, when it is read, and one outside its range is an error. `-1`
//! for a lowest share, `NaN` for any bound and `5` for 5% look like a bar, and
//! nothing fails to clear them (1.0.0-rc.9 review).

/// What kind of number it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// A part of a whole: a score, a rate, the items that overlap.
    Share,
    /// How far a score may fall.
    Drop,
    /// A confidence level, or the error rate that is left of one.
    Confidence,
    /// The confidence that a model states of an answer.
    Stated,
    /// The half-width of an interval around a share.
    HalfWidth,
    Cosine,
    /// Cohen's kappa.
    Agreement,
    /// How far two numbers may be apart. Within `inf` every answer is right.
    Tolerance,
    /// A price or a temperature.
    Amount,
    /// Of a metric that can be any number.
    Bound,
    /// A share in per cent, as `codeproof.toml` has them.
    Percent,
}

impl Limit {
    /// `v`, if it can be one.
    pub fn check(self, v: f64) -> Result<f64, String> {
        let closed = |lo: f64, hi: f64| (lo..=hi).contains(&v);
        let inside = v > 0.0 && v < 1.0;
        let (ok, what) = match self {
            Self::Share => (
                closed(0.0, 1.0),
                "is not a share in [0, 1]: 5% of the items are 0.05",
            ),
            Self::Drop => (
                closed(0.0, 1.0),
                "is not in [0, 1]: scores are fractions, so 5 points are 0.05",
            ),
            Self::Confidence => (inside, "is not a confidence level in (0, 1)"),
            Self::Stated => (closed(0.0, 1.0), "is not a confidence in [0, 1]"),
            Self::HalfWidth => (inside, "is not in (0, 1): 5 points are 0.05"),
            Self::Cosine => (closed(-1.0, 1.0), "is not a cosine similarity in [-1, 1]"),
            Self::Agreement => (
                closed(-1.0, 1.0),
                "is not an agreement (Cohen's κ) in [-1, 1]",
            ),
            Self::Tolerance => (
                v.is_finite() && v >= 0.0,
                "is not a tolerance: a number, 0 or more",
            ),
            Self::Amount => (v.is_finite() && v >= 0.0, "is not a number, 0 or more"),
            Self::Bound => (v.is_finite(), "is not a finite number"),
            Self::Percent => (closed(0.0, 100.0), "is not a percentage in [0, 100]"),
        };
        if ok {
            Ok(v)
        } else {
            Err(format!("{v} {what}"))
        }
    }

    /// Reads one from text, as the command line has it.
    pub fn parse(self, text: &str) -> Result<f64, String> {
        self.check(text.parse().map_err(|e| format!("{e}"))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_number_in_its_range_is_a_limit() {
        use Limit::*;
        let all = [
            (Share, [Some(0.0), Some(1.0), None, None]),
            (Drop, [Some(0.0), Some(1.0), None, None]),
            (Confidence, [None, None, None, None]),
            (Stated, [Some(0.0), Some(1.0), None, None]),
            (HalfWidth, [None, None, None, None]),
            (Cosine, [Some(0.0), Some(1.0), Some(-1.0), None]),
            (Agreement, [Some(0.0), Some(1.0), Some(-1.0), None]),
            (Tolerance, [Some(0.0), Some(1.0), None, Some(1.5)]),
            (Amount, [Some(0.0), Some(1.0), None, Some(1.5)]),
            (Bound, [Some(0.0), Some(1.0), Some(-1.0), Some(1.5)]),
            (Percent, [Some(0.0), Some(1.0), None, Some(1.5)]),
        ];
        for (limit, want) in all {
            for (v, want) in [0.0, 1.0, -1.0, 1.5].into_iter().zip(want) {
                assert_eq!(limit.check(v).ok(), want, "{limit:?} {v}");
            }
            assert_eq!(limit.check(0.5), Ok(0.5), "{limit:?}");
            for text in ["nan", "-nan", "inf", "-inf", "1e999", "", "five"] {
                assert!(limit.parse(text).is_err(), "{limit:?} {text:?}");
            }
        }
    }
}
