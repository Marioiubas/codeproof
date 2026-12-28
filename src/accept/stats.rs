//! Small, dependency-free statistics used by statistical and judgment
//! evidence: confidence intervals, paired comparisons, agreement and
//! percentiles.
//!
//! Every function is deterministic. Resampling methods take an explicit seed
//! so the same inputs always give the same interval, which keeps decision
//! records reproducible.

/// Two-sided standard-normal quantile for a confidence level, e.g. 0.95 → 1.96.
///
/// A level outside the open interval (0, 1) has no quantile and returns NaN,
/// so every interval built from it is malformed and
/// [`crate::accept::evidence::Estimate::defects`] rejects it. The level is
/// never silently moved: an estimate records the confidence its interval
/// was actually computed at.
pub fn z_for_confidence(confidence: f64) -> f64 {
    if !(confidence > 0.0 && confidence < 1.0) {
        return f64::NAN;
    }
    inverse_normal_cdf(1.0 - (1.0 - confidence) / 2.0)
}

/// `ln Γ(x)` for `x > 0` (Lanczos approximation, g = 7, n = 9; relative
/// error below 1e-13 for the arguments used here).
pub fn ln_gamma(x: f64) -> f64 {
    const G: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        // Reflection formula.
        let pi = std::f64::consts::PI;
        return (pi / (pi * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut a = G[0];
    let t = x + 7.5;
    for (i, g) in G.iter().enumerate().skip(1) {
        a += g / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Regularized incomplete beta function `I_x(a, b)` (continued fraction,
/// Lentz's method).
pub fn regularized_incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_front = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln();
    // The continued fraction converges fast for x < (a + 1) / (a + b + 2).
    if x > (a + 1.0) / (a + b + 2.0) {
        return 1.0 - regularized_incomplete_beta(b, a, 1.0 - x);
    }
    const TINY: f64 = 1e-300;
    let mut c = 1.0;
    let mut d = 1.0 - (a + b) * x / (a + 1.0);
    if d.abs() < TINY {
        d = TINY;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=10_000 {
        let m = m as f64;
        let m2 = 2.0 * m;
        let aa = m * (b - m) * x / ((a + m2 - 1.0) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < TINY {
            d = TINY;
        }
        c = 1.0 + aa / c;
        if c.abs() < TINY {
            c = TINY;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + m) * (a + b + m) * x / ((a + m2) * (a + m2 + 1.0));
        d = 1.0 + aa * d;
        if d.abs() < TINY {
            d = TINY;
        }
        c = 1.0 + aa / c;
        if c.abs() < TINY {
            c = TINY;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            break;
        }
    }
    (ln_front.exp() * h / a).clamp(0.0, 1.0)
}

/// The `p`-quantile of Beta(a, b), by bisection on the regularized
/// incomplete beta function.
pub fn beta_quantile(p: f64, a: f64, b: f64) -> f64 {
    if p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if regularized_incomplete_beta(a, b, mid) < p {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo < 1e-15 {
            break;
        }
    }
    0.5 * (lo + hi)
}

/// One-sided exact (Clopper–Pearson) bounds for a binomial proportion:
/// `P(p < lower) ≤ alpha` and `P(p > upper) ≤ alpha`.
pub fn clopper_pearson_bounds(successes: usize, n: usize, alpha: f64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let k = successes.min(n) as f64;
    let n = n as f64;
    let lower = if k == 0.0 {
        0.0
    } else {
        beta_quantile(alpha, k, n - k + 1.0)
    };
    let upper = if k == n {
        1.0
    } else {
        beta_quantile(1.0 - alpha, k + 1.0, n - k)
    };
    (lower, upper)
}

/// Two-sided exact (Clopper–Pearson) interval for a binomial proportion.
pub fn clopper_pearson_interval(successes: usize, n: usize, confidence: f64) -> (f64, f64) {
    if !(confidence > 0.0 && confidence < 1.0) {
        return (f64::NAN, f64::NAN);
    }
    clopper_pearson_bounds(successes, n, (1.0 - confidence) / 2.0)
}

/// Exact, conservative interval for the difference of two paired
/// proportions, `(c − b) / n`, from the discordant counts: `c` items only the
/// candidate got right, `b` items only the baseline got right, out of `n`
/// paired items.
///
/// The difference equals `p_c − p_b`, where `p_c` and `p_b` are the
/// probabilities of the two discordant outcomes. Each bound combines
/// one-sided Clopper–Pearson bounds on `p_c` and `p_b` at `alpha / 4`, so by
/// the union bound the two-sided interval covers with probability at least
/// `confidence`. It never has zero width while `n` is finite, which is what
/// a paired bootstrap gives when there are no discordant pairs at all. It is
/// wider than [`paired_difference_interval`].
pub fn paired_difference_exact_interval(
    b: usize,
    c: usize,
    n: usize,
    confidence: f64,
) -> (f64, f64, f64) {
    if n == 0 || !(confidence > 0.0 && confidence < 1.0) {
        return (f64::NAN, f64::NAN, f64::NAN);
    }
    let alpha = (1.0 - confidence) / 4.0;
    let (c_lo, c_hi) = clopper_pearson_bounds(c, n, alpha);
    let (b_lo, b_hi) = clopper_pearson_bounds(b, n, alpha);
    let delta = (c as f64 - b as f64) / n as f64;
    (delta, (c_lo - b_hi).max(-1.0), (c_hi - b_lo).min(1.0))
}

/// How probable a difference of `(c − b) / n` or a larger one is if the true
/// one is `delta`: the one-sided p-value of "the difference is not above
/// `delta`" for paired proportions, with `b` and `c` as in
/// [`paired_difference_exact_interval`].
///
/// The probability is exact, of a sum of `n` items that count −1, 0 or +1. How
/// often the two answers differ is not known, and is taken where the data
/// are most likely given `delta` (the restricted estimate of Tango 1998). The
/// normal approximation of that score test says up to five times too much at
/// high levels, on the side where the difference is skewed.
///
/// It is not proved to keep the stated rate, but was checked by adding up
/// every outcome, at levels from 80% to 99.99%. From 30 items on, with
/// margins up to 0.2, a drop as large as the margin passes up to about 1.3% of
/// the rate more often than stated: in 15 of about 5,600 cases with 30 to 80
/// items, the worst with 37 items, a margin of 0.15 and 99.99%; by less than
/// 0.1% at 80%, and never at 90%, 95% and 99%. On the other side of the
/// interval the rate is up to 8% of itself higher (0.027 for 0.025; up to 10%
/// below 30 items), where few items differ: that of a wrong fail, and also
/// that of a wrong pass where an improvement is demanded (`min` above 0).
/// Below 15 items, any wrong pass can be up to 9% more frequent than stated.
/// `v100_rc11_log_tests` repeats the worst cases.
pub fn paired_difference_p(b: usize, c: usize, n: usize, delta: f64) -> f64 {
    if n == 0 || b + c > n || !(-1.0..=1.0).contains(&delta) {
        return f64::NAN;
    }
    let size = n as f64;
    // The rarer outcome has the probability `q`, the other one `q + gap`.
    let gap = delta.abs();
    let (rarer, other) = if delta < 0.0 { (c, b) } else { (b, c) };
    let (rarer, other) = (rarer as f64, other as f64);
    let half = (2.0 * size + rarer - other) * gap - rarer - other;
    let q = (half * half + 8.0 * size * rarer * gap * (1.0 - gap)).sqrt() - half;
    let q = (q / (4.0 * size)).clamp(0.0, (1.0 - gap) / 2.0);
    let differ = 2.0 * q + gap;
    let wins = if delta < 0.0 { q } else { q + gap };
    let ahead = c as i64 - b as i64;
    if differ <= 0.0 {
        return if ahead <= 0 { 1.0 } else { 0.0 };
    }
    // Over every number of items that differ, from the likeliest one outwards.
    let given = |d: usize| {
        let least = (d as i64 + ahead + 1).div_euclid(2).max(0) as usize;
        binomial_pmf(d, n, differ) * upper_tail_sum(least, d, wins / differ)
    };
    let likeliest = ((size + 1.0) * differ).floor().min(size) as usize;
    let negligible = |d: &usize| binomial_pmf(*d, n, differ) > 1e-22;
    let above: f64 = (likeliest..=n).take_while(negligible).map(given).sum();
    let below = (0..likeliest).rev().take_while(negligible);
    (above + below.map(given).sum::<f64>()).min(1.0)
}

fn binomial_pmf(k: usize, n: usize, p: f64) -> f64 {
    // `0 · ln 0` is 0 here.
    let times_ln = |k: usize, p: f64| if k == 0 { 0.0 } else { k as f64 * p.ln() };
    let ways = |n: usize| ln_gamma(n as f64 + 1.0);
    (ways(n) - ways(k) - ways(n - k) + times_ln(k, p) + times_ln(n - k, 1.0 - p)).exp()
}

/// `P(X ≥ x)` for `X ~ Binomial(n, p)`, term by term: away from the middle,
/// each is smaller than the one before, so a small tail is as exact as a
/// large one.
fn upper_tail_sum(x: usize, n: usize, p: f64) -> f64 {
    if x == 0 {
        return 1.0;
    }
    if x > n || p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let odds = p / (1.0 - p);
    let mut sum = 0.0;
    if x as f64 > n as f64 * p {
        let mut term = binomial_pmf(x, n, p);
        for k in x..=n {
            sum += term;
            if term <= sum * 1e-17 {
                break;
            }
            term *= (n - k) as f64 / (k + 1) as f64 * odds;
        }
        return sum.min(1.0);
    }
    let mut term = binomial_pmf(x - 1, n, p);
    for k in (0..x).rev() {
        sum += term;
        if term <= sum * 1e-17 {
            break;
        }
        term *= k as f64 / (n - k + 1) as f64 / odds;
    }
    (1.0 - sum).max(0.0)
}

/// Interval for the difference of two paired proportions, `(c − b) / n`: all
/// differences that the test of [`paired_difference_p`] does not reject, at
/// half of the error on each side. Returns the difference and its bounds.
/// `lower ≥ −margin` is the test of non-inferiority, `upper < −margin` that
/// of a drop beyond the margin.
///
/// One more loss never makes a better verdict. One more win can make a worse
/// one, at levels like 99.9% and with few items: of 47 with a margin of 0.15,
/// no difference at all passes, one win and no loss is inconclusive, and two
/// wins pass. None was found at 80%, 95% and 99%.
pub fn paired_difference_interval(
    b: usize,
    c: usize,
    n: usize,
    confidence: f64,
) -> (f64, f64, f64) {
    if n == 0 || b + c > n || !(confidence > 0.0 && confidence < 1.0) {
        return (f64::NAN, f64::NAN, f64::NAN);
    }
    let alpha = (1.0 - confidence) / 2.0;
    let delta = (c as f64 - b as f64) / n as f64;
    let lower = |b, c| paired_difference_lower(b, c, n, alpha);
    (delta, lower(b, c), -lower(c, b))
}

fn paired_difference_lower(b: usize, c: usize, n: usize, alpha: f64) -> f64 {
    let (mut out, mut within) = (-1.0, (c as f64 - b as f64) / n as f64);
    while within - out > 1e-9 {
        let mid = 0.5 * (out + within);
        if paired_difference_p(b, c, n, mid) <= alpha {
            out = mid;
        } else {
            within = mid;
        }
    }
    out
}

/// The least lower and the greatest upper bound of
/// [`paired_difference_interval`] where up to `or_b` more items can be losses
/// and up to `or_c` more can be wins.
///
/// One more loss never raises the lower bound, but one more win can lower it.
/// So every number of wins is tried, with one value of
/// [`paired_difference_p`] each, up to where it is a hundredth of what would
/// change the bound: over all more wins it was never seen to rise again by
/// more than a factor of 8 (20 to 500 items, differences from −0.4 to 0.05).
pub fn paired_difference_bounds(
    (b, or_b): (usize, usize),
    (c, or_c): (usize, usize),
    n: usize,
    confidence: f64,
) -> (f64, f64) {
    if n == 0 || b + or_b + c + or_c > n || !(confidence > 0.0 && confidence < 1.0) {
        return (f64::NAN, f64::NAN);
    }
    let alpha = (1.0 - confidence) / 2.0;
    let least = |b: usize, c: usize, or_c: usize| {
        let mut least = paired_difference_lower(b, c, n, alpha);
        for c in c + 1..=c + or_c {
            let p = paired_difference_p(b, c, n, least);
            if p > alpha {
                least = paired_difference_lower(b, c, n, alpha).min(least);
            } else if p <= alpha / 100.0 {
                break;
            }
        }
        least
    };
    (least(b + or_b, c, or_c), -least(c + or_c, b, or_b))
}

/// The two-sided confidence level for the `look`-th (1-based) of an
/// unbounded series of repeated looks at the same quantity, such that the
/// whole series keeps an overall error rate of `1 − confidence`: look `k`
/// spends `α · 6 / (π² k²)`, and those terms sum to `α`. Intervals built at
/// these levels form an always-valid confidence sequence, so monitoring can
/// look as often as it likes without inflating false alarms.
pub fn sequential_confidence(confidence: f64, look: u32) -> f64 {
    if !(confidence > 0.0 && confidence < 1.0) || look == 0 {
        return f64::NAN;
    }
    let alpha = 1.0 - confidence;
    let k = f64::from(look);
    1.0 - alpha * 6.0 / (std::f64::consts::PI.powi(2) * k * k)
}

/// Inverse of the standard normal CDF (Acklam's rational approximation,
/// relative error below 1.2e-9).
pub fn inverse_normal_cdf(p: f64) -> f64 {
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    let p = p.clamp(1e-300, 1.0 - 1e-16);
    let p_low = 0.024_25;
    if p < p_low {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= 1.0 - p_low {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    }
}

/// `P(X ≥ x)` for `X ~ Binomial(n, p)`, exactly (`I_p(x, n − x + 1)`).
pub fn binomial_upper_tail(x: usize, n: usize, p: f64) -> f64 {
    if x == 0 {
        return 1.0;
    }
    if x > n {
        return 0.0;
    }
    regularized_incomplete_beta(x as f64, (n - x + 1) as f64, p).clamp(0.0, 1.0)
}

/// `P(X ≤ x)` for `X ~ Binomial(n, p)`, exactly (`1 − I_p(x + 1, n − x)`).
pub fn binomial_lower_tail(x: usize, n: usize, p: f64) -> f64 {
    if x >= n {
        return 1.0;
    }
    (1.0 - regularized_incomplete_beta((x + 1) as f64, (n - x) as f64, p)).clamp(0.0, 1.0)
}

/// Wilson score interval for a binomial proportion. Returns `(lower, upper)`.
/// With `n == 0` the interval is the whole range `[0, 1]`.
pub fn wilson_interval(successes: usize, n: usize, confidence: f64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    wilson_interval_of(successes as f64 / n as f64, n, confidence)
}

/// [`wilson_interval`] of the share `p` of `n` items, which need not be one of
/// whole items: the mean over several trials is not.
pub fn wilson_interval_of(p: f64, n: usize, confidence: f64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let z = z_for_confidence(confidence);
    if z.is_nan() || p.is_nan() {
        // `f64::max`/`min` would turn NaN bounds into [0, 1] below.
        return (f64::NAN, f64::NAN);
    }
    let n_f = n as f64;
    let z2 = z * z;
    let denom = 1.0 + z2 / n_f;
    let centre = (p + z2 / (2.0 * n_f)) / denom;
    let half = z * ((p * (1.0 - p) / n_f + z2 / (4.0 * n_f * n_f)).sqrt()) / denom;
    ((centre - half).max(0.0), (centre + half).min(1.0))
}

/// How many whole items out of `n` the share `value` has at least, and at most:
/// one number for a share of whole items, its two neighbours for any other
/// (a mean of several gradings, or one written with few decimals). A test that
/// counts items takes the one that speaks against what it is to show.
pub fn whole_items(value: f64, n: usize) -> (usize, usize) {
    let x = value * n as f64;
    let nearest = x.round();
    // Dividing, writing, reading and multiplying are inexact by this much.
    if (x - nearest).abs() <= 4.0 * f64::EPSILON * x {
        return (nearest as usize, nearest as usize);
    }
    (x.floor() as usize, x.ceil() as usize)
}

/// `stated` as the number of whole items behind the share `value` of `n`, if
/// they agree: 295 of 300 is 0.983 when that is written with three decimals.
/// A number does not keep the zeros at its end, so 0.9 may be 0.90, and 1 is
/// not taken for half of anything.
pub fn stated_items(value: f64, n: usize, stated: f64) -> Option<usize> {
    let written = value.to_string();
    let decimals = written.split_once('.').map_or(0, |(_, d)| d.len()).max(2);
    let half = 0.5 * 10_f64.powi(-i32::try_from(decimals).ok()?);
    let whole = stated.fract() == 0.0 && (0.0..=n as f64).contains(&stated);
    let near = (stated / n as f64 - value).abs() <= half + 4.0 * f64::EPSILON;
    (whole && near).then_some(stated as usize)
}

/// Deterministic xorshift64* generator for resampling.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

pub fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

/// Whether so many resamples say where the bounds at `confidence` are: at
/// least ten of them must lie beyond each. Above that level the interval of a
/// percentile bootstrap stops growing (1.0.0-rc.10 audit).
pub fn bootstrap_resolves(confidence: f64, iterations: usize) -> bool {
    // A hair less, because 1 − 0.995 is not 0.005.
    (1.0 - confidence) / 2.0 * iterations as f64 >= 10.0 - 1e-9
}

/// Percentile bootstrap interval for the mean. Returns `(lower, upper)`. It is
/// no wider than the resamples are, so ask [`bootstrap_resolves`] first; with
/// less than one of them beyond a bound there is none (NaN).
pub fn bootstrap_mean_interval(
    values: &[f64],
    confidence: f64,
    iterations: usize,
    seed: u64,
) -> (f64, f64) {
    if values.is_empty() {
        return (f64::NEG_INFINITY, f64::INFINITY);
    }
    let beyond = (1.0 - confidence) / 2.0 * iterations as f64;
    if !(confidence > 0.0 && confidence < 1.0 && beyond >= 1.0 - 1e-9) {
        return (f64::NAN, f64::NAN);
    }
    let mut rng = Rng::new(seed);
    let n = values.len();
    let mut means: Vec<f64> = (0..iterations.max(1))
        .map(|_| (0..n).map(|_| values[rng.below(n)]).sum::<f64>() / n as f64)
        .collect();
    means.sort_by(|a, b| a.total_cmp(b));
    let alpha = (1.0 - confidence) / 2.0;
    (
        quantile_sorted(&means, alpha),
        quantile_sorted(&means, 1.0 - alpha),
    )
}

/// Interval for the mean paired difference `candidate - baseline`, by
/// resampling pairs. Both slices must have the same length. For answers that
/// are right or wrong use [`paired_difference_interval`]: this one passed a
/// drop as large as the margin about twice as often as stated. Nothing here
/// calls it any more; it stays because it is part of the published API.
pub fn paired_bootstrap_difference(
    candidate: &[f64],
    baseline: &[f64],
    confidence: f64,
    iterations: usize,
    seed: u64,
) -> (f64, f64, f64) {
    let diffs: Vec<f64> = candidate.iter().zip(baseline).map(|(c, b)| c - b).collect();
    let (lo, hi) = bootstrap_mean_interval(&diffs, confidence, iterations, seed);
    (mean(&diffs), lo, hi)
}

/// Exact two-sided McNemar test on the discordant pair counts: `b` pairs the
/// baseline got right and the candidate got wrong, `c` the reverse. Returns
/// the p-value.
pub fn mcnemar_exact_p(b: usize, c: usize) -> f64 {
    let n = b + c;
    if n == 0 {
        return 1.0;
    }
    let k = b.min(c);
    // P(X <= k) for X ~ Binomial(n, 0.5), computed in log space.
    let ln_half_n = n as f64 * 0.5f64.ln();
    let mut cdf = 0.0;
    for i in 0..=k {
        cdf += (ln_choose(n, i) + ln_half_n).exp();
    }
    (2.0 * cdf).min(1.0)
}

fn ln_choose(n: usize, k: usize) -> f64 {
    ln_factorial(n) - ln_factorial(k) - ln_factorial(n - k)
}

fn ln_factorial(n: usize) -> f64 {
    (2..=n).map(|i| (i as f64).ln()).sum()
}

/// Cohen's kappa between two raters over the same items. Labels are compared
/// as strings. Returns `None` when there are no items.
pub fn cohen_kappa(pairs: &[(String, String)]) -> Option<f64> {
    if pairs.is_empty() {
        return None;
    }
    use std::collections::BTreeMap;
    let n = pairs.len() as f64;
    let observed = pairs.iter().filter(|(a, b)| a == b).count() as f64 / n;
    let mut ca: BTreeMap<&str, f64> = BTreeMap::new();
    let mut cb: BTreeMap<&str, f64> = BTreeMap::new();
    for (a, b) in pairs {
        *ca.entry(a.as_str()).or_default() += 1.0;
        *cb.entry(b.as_str()).or_default() += 1.0;
    }
    let expected: f64 = ca
        .iter()
        .map(|(label, count)| count / n * cb.get(label).copied().unwrap_or(0.0) / n)
        .sum();
    if (1.0 - expected).abs() < 1e-12 {
        // Both raters used one identical label throughout. Kappa is 0/0:
        // nothing was measured about the judge's ability to discriminate,
        // so agreement is undefined, never "perfect".
        return None;
    }
    Some((observed - expected) / (1.0 - expected))
}

/// Linear-interpolated quantile (`q` in `[0, 1]`) of an ascending-sorted slice.
pub fn quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    sorted[lo] + (sorted[hi] - sorted[lo]) * frac
}

/// Quantile of unsorted values.
pub fn quantile(values: &[f64], q: f64) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    quantile_sorted(&v, q)
}

/// Smallest sample size whose Wilson interval at proportion `p` has a
/// half-width of at most `margin`.
///
/// The half-width is `z √(p(1-p)n + z²/4) / (n + z²)`, which only falls with
/// `n`; solved for `n + z²`. The normal approximation `z² p(1-p) / margin²`
/// says 1 at `p = 1` (1.0.0-rc.9 audit).
pub fn required_sample_size(p: f64, margin: f64, confidence: f64) -> usize {
    if margin <= 0.0 {
        return usize::MAX;
    }
    let z = z_for_confidence(confidence);
    if !z.is_finite() || !margin.is_finite() || p.is_nan() {
        // No sample size achieves an invalid confidence level.
        return usize::MAX;
    }
    let p = p.clamp(0.0, 1.0);
    let (z2, pq, m2) = (z * z, p * (1.0 - p), margin * margin);
    let whole = z2 * (pq + (pq * pq + m2 * (1.0 - 4.0 * pq)).max(0.0).sqrt()) / (2.0 * m2);
    // A hair less, so that rounding errors do not add an item.
    ((whole - z2) * (1.0 - 1e-12)).ceil().max(1.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn z_matches_known_values() {
        assert!((z_for_confidence(0.95) - 1.959_964).abs() < 1e-4);
        assert!((z_for_confidence(0.99) - 2.575_829).abs() < 1e-4);
    }

    #[test]
    fn wilson_matches_reference() {
        // 90/100 at 95%: reference interval [0.8256, 0.9448].
        let (lo, hi) = wilson_interval(90, 100, 0.95);
        assert!((lo - 0.8256).abs() < 1e-3, "{lo}");
        assert!((hi - 0.9448).abs() < 1e-3, "{hi}");
        assert_eq!(wilson_interval(0, 0, 0.95), (0.0, 1.0));
    }

    #[test]
    fn mcnemar_exact_reference() {
        // b=1, c=9: two-sided exact p = 0.02148.
        assert!((mcnemar_exact_p(1, 9) - 0.021_484).abs() < 1e-4);
        assert_eq!(mcnemar_exact_p(0, 0), 1.0);
    }

    #[test]
    fn kappa_reference() {
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        let pairs = vec![p("y", "y"), p("y", "n"), p("n", "n"), p("n", "n")];
        // po = 0.75, pe = 0.5*0.25 + 0.5*0.75 = 0.5 → kappa 0.5
        assert!((cohen_kappa(&pairs).unwrap() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn bootstrap_is_deterministic_and_brackets_mean() {
        let v: Vec<f64> = (0..50).map(|i| (i % 2) as f64).collect();
        let a = bootstrap_mean_interval(&v, 0.95, 500, 7);
        let b = bootstrap_mean_interval(&v, 0.95, 500, 7);
        assert_eq!(a, b);
        assert!(a.0 < 0.5 && a.1 > 0.5);
    }

    #[test]
    fn quantiles() {
        let v = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(quantile(&v, 0.5), 2.5);
        assert_eq!(quantile(&v, 1.0), 4.0);
    }

    #[test]
    fn binomial_tails_match_direct_sums() {
        let n = 20;
        let p: f64 = 0.3;
        let pmf = |k: usize| {
            let mut c = 1.0;
            for i in 0..k {
                c *= (n - i) as f64 / (i + 1) as f64;
            }
            c * p.powi(k as i32) * (1.0 - p).powi((n - k) as i32)
        };
        for x in 0..=n {
            let up: f64 = (x..=n).map(pmf).sum();
            let lo: f64 = (0..=x).map(pmf).sum();
            assert!(
                (binomial_upper_tail(x, n, p) - up).abs() < 1e-9,
                "upper {x}"
            );
            assert!(
                (binomial_lower_tail(x, n, p) - lo).abs() < 1e-9,
                "lower {x}"
            );
        }
    }
}
