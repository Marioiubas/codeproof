/// Pulumi has no CLI option that is fast enough to get this for us, but finding
/// the location is simple. We get it ourselves.
fn stack_name(project_file: &Path, context: &Context) -> Option<String> {
    let contents = read_file(project_file).ok()?;
    let project: PulumiProject = serde_saphyr::from_str(&contents).ok()?;
    log::trace!("Parsed {project_file:?} into yaml");

    let name = project.name?;
    log::trace!("Found project name: {name:?}");

    let project_backend = project.backend.and_then(|backend| backend.url);

    let workspace_file = get_pulumi_workspace(context, &name, project_file)
        .map(File::open)?
        .ok()?;
    log::trace!("Trying to read workspace_file: {workspace_file:?}");
    let workspace: Workspace = match serde_json::from_reader(workspace_file) {
        Ok(k) => k,
        Err(e) => {
            log::debug!("Failed to parse workspace file: {e}");
            return None;
        }
    };
    log::trace!("Read workspace_file: {workspace:?}");

    let backend = current_backend_url(context, project_backend);
    log::trace!("Looking for a stack selected for backend {backend:?}");

    selected_stack(workspace, backend.as_deref())
}
