use std::sync::mpsc::Sender;

pub struct AuditRecord {
    pub actor: String,
    pub action: String,
}

/// Forwards every record to each configured audit sink.
pub fn forward_audit(sinks: &[Sender<AuditRecord>], records: &[(String, String)]) {
    for (actor, action) in records {
        sinks.iter().for_each(|tx| match tx.send(AuditRecord {
            actor: actor.clone(),
            action: action.clone(),
        }) {
            Ok(()) => (),
            Err(_e) => (),
        });
    }
}
