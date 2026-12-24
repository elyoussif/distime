use crate::components::ui;

pub async fn panel(
    config: &runtime::Config,
    intents: u64,
    registry: &kernel::registry::SystemsRegistry,
    elapsed: std::time::Duration,
) {
    let table = registry.read().await;
    let application = table.keys().next().map(String::as_str).unwrap_or("none");

    let mut commands = 0usize;
    let mut events = 0usize;
    let mut recurring = 0usize;
    let mut templates = 0usize;
    let mut ids = 0usize;
    for handle in table.values() {
        let state = handle.state.read().await;
        commands += state.commands.len();
        events += state.api_routes.events.len();
        ids += state.routes.components.len() + state.routes.modals.len();
        for job in state.api_routes.jobs.values() {
            if job.cron.is_some() {
                recurring += 1;
            } else {
                templates += 1;
            }
        }
    }

    let project = std::env::current_dir()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "distime".into());

    ui::rule(&project);
    ui::fields(&[
        ("application", application),
        ("commands", &commands.to_string()),
        ("events", &events.to_string()),
        (
            "jobs",
            &format!("{recurring} recurring · {templates} templates"),
        ),
        ("ids", &format!("{ids} used")),
        ("intents", &format!("{intents:#x}")),
        ("database", &config.database_path),
    ]);
    ui::blank();

    for (bit, name) in manifest::intents::PRIVILEGED {
        if intents & bit != 0 {
            ui::warn(&format!(
                "privileged intent '{name}' must be enabled in the developer portal"
            ));
        }
    }

    let workers: usize = kernel::registry::Lane::ALL
        .iter()
        .map(|lane| lane.concurrency())
        .sum();
    let active_workers = if application == "none" { 0 } else { workers };
    ui::ok(&format!("ready · {active_workers} workers · {elapsed:?}"));
}
