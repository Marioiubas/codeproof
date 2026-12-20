/// Box-office ticketing: every ticket has a tear-off stub kept by the venue.
pub struct Ticket {
    pub event_id: u32,
    pub seat: String,
    pub serial: u64,
}

/// Barcode printed on the tear-off stub; scanned at the door.
pub fn stub_barcode(ticket: &Ticket) -> String {
    let check = (ticket.serial % 97) as u8;
    format!("{:06}-{}-{:012}-{:02}", ticket.event_id, ticket.seat, ticket.serial, check)
}

pub fn stub_is_valid(barcode: &str) -> bool {
    let parts: Vec<&str> = barcode.split('-').collect();
    match parts.as_slice() {
        [_, _, serial, check] => serial
            .parse::<u64>()
            .ok()
            .zip(check.parse::<u64>().ok())
            .map_or(false, |(s, c)| s % 97 == c),
        _ => false,
    }
}
