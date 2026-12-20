use leptos::leptos_dom::helpers::set_timeout;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactSummary {
    pub id: usize,
    pub first_name: String,
    pub last_name: String,
}

pub async fn get_contacts(_search: String) -> Vec<ContactSummary> {
    // fake an API call with an artificial delay
    _ = delay(Duration::from_millis(300)).await;
    vec![
        ContactSummary {
            id: 0,
            first_name: "Bill".into(),
            last_name: "Smith".into(),
        },
        ContactSummary {
            id: 1,
            first_name: "Tim".into(),
            last_name: "Jones".into(),
        },
        ContactSummary {
            id: 2,
            first_name: "Sally".into(),
            last_name: "Stevens".into(),
        },
    ]
}
