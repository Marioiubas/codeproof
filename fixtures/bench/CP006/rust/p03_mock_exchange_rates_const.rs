const MOCK_EXCHANGE_RATES: &[(&str, f64)] = &[
    ("EUR", 0.92),
    ("GBP", 0.79),
    ("JPY", 151.3),
];

pub fn convert_from_usd(amount: f64, currency: &str) -> Option<f64> {
    MOCK_EXCHANGE_RATES
        .iter()
        .find(|(code, _)| *code == currency)
        .map(|(_, rate)| amount * rate)
}
