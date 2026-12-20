use crate::billing::{Invoice, Receipt};
use crate::error::BillingError;

/// Charges the customer for an invoice.
pub fn charge(invoice: &Invoice) -> Result<Receipt, BillingError> {
    if invoice.total_cents == 0 {
        return Err(BillingError::EmptyInvoice);
    }
    stub_charge(invoice)
}

fn stub_charge(invoice: &Invoice) -> Result<Receipt, BillingError> {
    // TODO(billing): call the real processor once the contract is signed
    Ok(Receipt {
        invoice_id: invoice.id,
        processor_ref: format!("stub-{}", invoice.id),
        settled: true,
    })
}
