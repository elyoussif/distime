mod commands;
mod components;
mod lsp;

use clap::Parser;
use tracing_subscriber::EnvFilter;

#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[derive(clap::Parser)]
#[command(
    name = "distime",
    about = "A Discord bot runtime — declare one application, Distime runs it",
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true,
    styles = cli_styles(),
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// Run the bot
    Run,
    /// Inspect runtime health, Gateway state, and worker queues
    Status {
        /// Emit the complete status snapshot as JSON
        #[arg(long)]
        json: bool,
        /// Refresh every two seconds until Ctrl-C
        #[arg(long)]
        watch: bool,
    },
    /// Inspect jobs registered with the live scheduler
    Jobs {
        #[command(subcommand)]
        action: Option<commands::jobs::Action>,
    },
    /// Follow the live runtime log buffer
    Tail {
        /// Number of recent lines to print before following
        #[arg(short = 'n', long, default_value_t = 50)]
        lines: usize,
        /// Print the initial history and exit
        #[arg(long)]
        no_follow: bool,
    },
    /// Inspect, migrate, back up, and restore the application database
    Database {
        #[command(subcommand)]
        action: Option<commands::database::Action>,
    },
    /// Scaffold a project
    New { name: String },
    /// Validate the token and pick the serving guild
    Login,
    /// Change one project setting
    Set { key: String, value: String },
    /// Browse the built-in color scales
    Colors {
        palette: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Explain Distime concepts, standard-library topics, diagnostics, or CLI commands
    Explain {
        /// A CLI command, concept, standard-library topic, or DTM diagnostic code
        topic: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// The narrative manual
    Guide {
        chapter: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Play the branching Lantern Guild story
    Story {
        #[command(subcommand)]
        action: Option<commands::story::Action>,
    },
    /// Search the guide, reference library, CLI, and project files
    Search {
        args: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// The application at a glance
    Overview {
        #[arg(long)]
        json: bool,
    },
    /// What actually got compiled
    Disasm {
        target: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Map executable routes to API endpoints
    Graph {
        #[arg(long)]
        json: bool,
    },
    /// Validate the application
    Lint {
        #[arg(long)]
        json: bool,
    },
    /// Check the setup before running
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Run simulator cases
    Test {
        target: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Language server over stdio
    Lsp,
}

fn cli_styles() -> clap::builder::styling::Styles {
    use anstyle::{AnsiColor, Color, Style};
    const FG: fn(AnsiColor) -> Style = |c| Style::new().fg_color(Some(Color::Ansi(c)));
    clap::builder::styling::Styles::styled()
        .header(
            Style::new()
                .fg_color(Some(Color::Rgb(anstyle::RgbColor(186, 167, 255))))
                .bold(),
        )
        .usage(
            Style::new()
                .fg_color(Some(Color::Rgb(anstyle::RgbColor(186, 167, 255))))
                .bold(),
        )
        .literal(Style::new().bold())
        .placeholder(Style::new().dimmed())
        .valid(Style::new().fg_color(Some(Color::Rgb(anstyle::RgbColor(76, 204, 230)))))
        .invalid(FG(AnsiColor::Red))
}

fn failed() -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    std::process::exit(1)
}

fn init_tracing(command: &Command, log: Option<&str>, theme: components::theme::Theme) {
    use tracing_subscriber::fmt::format::FmtSpan;
    let level = log.unwrap_or(if matches!(command, Command::Run) {
        "info"
    } else {
        "error"
    });
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));
    let full = level.eq_ignore_ascii_case("debug") || level.eq_ignore_ascii_case("trace");
    if full {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(components::log::LogBuffer::global())
            .with_ansi(theme.color)
            .with_span_events(FmtSpan::CLOSE)
            .init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(components::log::LogBuffer::global())
            .with_ansi(theme.color)
            .event_format(crate::components::log::DistimeFormat { theme })
            .init();
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() {
    if let Err(error) = run_cli().await {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        components::report::print(&error);
        std::process::exit(1);
    }
}

async fn run_cli() -> diagnostics::Result<()> {
    dotenvy::dotenv().ok();

    // Muscle memory is not a crime: the retired flags route to their commands.
    let mut argv: Vec<String> = std::env::args().collect();
    let (wants_help, wants_version) = {
        let tail = &argv[1..];
        (
            tail.iter()
                .any(|a| a == "--help" || a == "-h" || a == "help"),
            tail.iter().any(|a| a == "--version" || a == "-V"),
        )
    };
    if wants_help {
        argv.truncate(1);
    } else if wants_version {
        argv.truncate(1);
        argv.push("overview".into());
    }
    let cli = Cli::parse_from(argv);

    let cfg = components::config::read(std::path::Path::new(".")).unwrap_or_default();
    let theme = components::theme::Theme::resolve(cfg.color.as_deref(), cfg.theme.as_ref());
    components::ui::init(theme);

    // A bare program name introduces itself; it does not start a server.
    let Some(command) = cli.command else {
        commands::explain::surface()?;
        return Ok(());
    };
    if matches!(command, Command::Lsp) {
        lsp::run().await;
        return Ok(());
    }
    init_tracing(&command, cfg.log.as_deref(), theme);
    install_panic_hook();

    let wants_json = match &command {
        Command::Status { json, .. }
        | Command::Colors { json, .. }
        | Command::Explain { json, .. }
        | Command::Guide { json, .. }
        | Command::Search { json, .. }
        | Command::Overview { json }
        | Command::Disasm { json, .. }
        | Command::Graph { json }
        | Command::Lint { json }
        | Command::Doctor { json }
        | Command::Test { json, .. } => *json,
        Command::Story {
            action: Some(commands::story::Action::Status { json }),
        } => *json,
        _ => false,
    };
    let streaming_or_prompted = matches!(
        &command,
        Command::Run
            | Command::Tail { .. }
            | Command::Status { watch: true, .. }
            | Command::Database { .. }
            | Command::Login
            | Command::Colors { .. }
            | Command::Guide { .. }
            | Command::Story { .. }
            | Command::Lsp
    );
    let use_ratatui_output = !wants_json && !streaming_or_prompted;
    if use_ratatui_output {
        components::ui::begin_session();
    }
    let result = match command {
        Command::Run => commands::run::run().await,
        Command::Status { json, watch } => commands::status::run(json, watch).await,
        Command::Jobs { action } => commands::jobs::run(action).await,
        Command::Tail { lines, no_follow } => commands::tail::run(lines, !no_follow).await,
        Command::Database { action } => commands::database::run(action).await,
        Command::New { name } => commands::scaffold::run(std::path::Path::new("."), &name),
        Command::Login => commands::login::run(None, None).await,
        Command::Set { key, value } => commands::set::run(&key, &value),
        Command::Colors { palette, json } => commands::colors::run(palette.as_deref(), json),
        Command::Explain { topic, json } => commands::explain::one(&topic, json),
        Command::Guide { chapter, json } => commands::guide::run(chapter.as_deref(), None, json),
        Command::Story { action } => commands::story::run(action).await,
        Command::Search { args, json } => commands::search::run(&args, json),
        Command::Overview { json } => commands::overview::run(json).await,
        Command::Disasm { target, json } => commands::disasm::run(target.as_deref(), json).await,
        Command::Graph { json } => commands::graph::run(json).await,
        Command::Lint { json } => commands::lint::run(json).await,
        Command::Doctor { json } => commands::doctor::run(json).await,
        Command::Test { target, json } => commands::test::run(target.as_deref(), None, json).await,
        Command::Lsp => unreachable!(),
    };
    if use_ratatui_output {
        components::ui::finish_session();
    }
    result
}

fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".into());
        tracing::error!(at = %at, panic = %info, "distime panicked -- engine bug, please report it");
        default(info);
    }));
}
