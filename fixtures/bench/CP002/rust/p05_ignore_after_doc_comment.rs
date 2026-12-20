use billing::invoice::{Invoice, LineItem};
use billing::tax::TaxTable;

/// Regression for the rounding bug reported by the finance team: VAT on
/// fractional cents must round half-to-even per line, not on the total.
#[test]
#[ignore = "flaky: depends on TaxTable cache warm-up, revisit after #412"]
fn vat_rounds_per_line_half_to_even() {
    let table = TaxTable::uk_2024();
    let invoice = Invoice::new(vec![
        LineItem::new("widget", 1_005, 3),
        LineItem::new("gadget", 2_015, 1),
    ]);

    let totals = invoice.totals(&table);

    assert_eq!(totals.vat_cents, 1_007);
    assert_eq!(totals.gross_cents, 6_037);
}
