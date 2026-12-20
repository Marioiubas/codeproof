use anyhow::{ensure, Result};
use tarpack::Archive;

#[test]
fn archive_preserves_entry_order() -> Result<()> {
    let mut archive = Archive::new();
    archive.append("b.txt", b"two")?;
    archive.append("a.txt", b"one")?;

    let names: Vec<_> = archive.entries().map(|e| e.name().to_owned()).collect();
    ensure!(names == ["b.txt", "a.txt"], "entries reordered: {names:?}");
    Ok(())
}
