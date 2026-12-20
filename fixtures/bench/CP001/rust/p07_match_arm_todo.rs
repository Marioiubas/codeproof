#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    Usd,
    Eur,
    Jpy,
}

/// Formats an amount held in minor units for display.
pub fn format_amount(minor: i64, currency: Currency) -> String {
    match currency {
        Currency::Usd => format!("${}.{:02}", minor / 100, (minor % 100).abs()),
        Currency::Eur => format!("€{},{:02}", minor / 100, (minor % 100).abs()),
        Currency::Jpy => todo!(),
    }
}
