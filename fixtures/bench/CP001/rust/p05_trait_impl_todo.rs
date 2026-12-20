use crate::gateway::{ChargeError, PaymentGateway, Receipt};

pub struct StripeGateway {
    api_base: String,
    timeout_ms: u64,
}

impl StripeGateway {
    pub fn new(api_base: impl Into<String>) -> Self {
        Self { api_base: api_base.into(), timeout_ms: 5_000 }
    }
}

impl PaymentGateway for StripeGateway {
    fn charge(&self, customer_id: &str, cents: u64) -> Result<Receipt, ChargeError> {
        todo!("call the charges endpoint for {customer_id}")
    }

    fn refund(&self, receipt: &Receipt) -> Result<(), ChargeError> {
        todo!()
    }
}
