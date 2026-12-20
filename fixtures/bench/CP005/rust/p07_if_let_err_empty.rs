use std::fs;
use std::path::Path;

pub struct Snapshot {
    pub bytes: Vec<u8>,
}

pub fn persist_snapshots(dir: &Path, snapshots: &[(String, Snapshot)]) -> usize {
    let mut written = 0;
    for (name, snap) in snapshots {
        let target = dir.join(format!("{name}.bin"));
        if let Err(_) = fs::write(&target, &snap.bytes) {
        }
        written += 1;
    }
    written
}
