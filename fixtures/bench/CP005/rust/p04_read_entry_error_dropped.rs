pub fn uninstall_from(data_home: &Path) -> Result<Vec<PathBuf>> {
    let mut removed = Vec::new();
    let entry = entry_path(data_home);
    match std::fs::read_to_string(&entry) {
        Ok(text) if has_marker(&text) || written_by_an_older_zellij(&text) => {
            remove(&entry, &mut removed)?;
        },
        Ok(_) => {
            println!(
                "{} was not written by Zellij, so it was left alone",
                entry.display()
            );
        },
        Err(_) => {},
    }
    for (size, _) in icons() {
        remove(&icon_path(data_home, size), &mut removed)?;
    }
    removed.extend(remove_old_launcher(data_home)?);
    Ok(removed)
}
