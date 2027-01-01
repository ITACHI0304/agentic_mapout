use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use mapout::render::emit;
use mapout::{Engine, FindOptions, Request, init};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Small, current answers about a repository, for coding agents.
#[derive(Parser)]
#[command(version, arg_required_else_help = true)]
struct Cli {
    /// Project folder [default: nearest folder up with .mapout or .git]
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Limit {
    /// Most tokens to print
    #[arg(long, value_name = "TOKENS")]
    limit: Option<usize>,
}

#[derive(Args)]
struct Session {
    /// Share a task budget and skip previously delivered evidence.
    #[arg(long)]
    session: Option<String>,
    /// Estimated cumulative output tokens for this session.
    #[arg(long,requires="session",value_parser=clap::value_parser!(u32).range(50..))]
    brake: Option<u32>,
}

#[derive(Subcommand)]
enum Command {
    /// Most important files and symbols, or an outline of one file
    Map {
        #[command(flatten)]
        task: Session,
        path: Option<String>,
        #[command(flatten)]
        limit: Limit,
    },
    /// Rank source and supporting examples for a task or list of symbols
    Context {
        #[arg(required = true)]
        query: Vec<String>,
        /// Batch known symbols with nearby lines, skipping caller search.
        #[arg(long)]
        local: bool,
        #[command(flatten)]
        task: Session,
        #[command(flatten)]
        limit: Limit,
    },
    /// Where a symbol is defined and used
    #[command(visible_alias = "read")]
    Find {
        /// Name, Class.method or path:line; several share the limit
        #[arg(required = true, value_name = "NAME")]
        names: Vec<String>,
        /// Combine symbol links and bounded literal candidates for one query
        #[arg(long,conflicts_with_all=["pack","nav","edit","body","guesses","json"])]
        hybrid: bool,
        /// Show source blocks for editing, with a few call and test locations
        #[arg(long, conflicts_with_all = ["body", "guesses", "json"])]
        edit: bool,
        /// Batch definitions, sample imports and test excerpts in one read
        #[arg(long, conflicts_with_all = ["edit", "body", "guesses", "json"])]
        pack: bool,
        /// Exact definition ranges without the reference graph. Add --body for numbered lines.
        #[arg(long, conflicts_with_all=["pack","edit","session","guesses","json"])]
        nav: bool,
        /// Include only numbered lines matching this regular expression inside definitions
        #[arg(long, requires = "nav", conflicts_with = "body", value_name = "REGEX")]
        lines: Option<String>,
        /// Skip previously returned source. Use one ID per task. Combine with --pack
        /// for definitions, then omit --pack to read path:LO-HI ranges.
        #[arg(long, value_name="ID", conflicts_with_all=["edit","body","guesses","json"])]
        session: Option<String>,
        /// Total estimated output tokens for this session. Raise to resume.
        #[arg(long, requires="session",value_parser=clap::value_parser!(u32).range(50..))]
        brake: Option<u32>,
        /// Show non-test call lines containing this literal text (single line only)
        #[arg(long = "match", requires = "edit", value_name = "TEXT")]
        call_match: Option<String>,
        /// Print the source too
        #[arg(long)]
        body: bool,
        /// List uses that only match by name
        #[arg(long)]
        guesses: bool,
        /// Print every use as JSON, whatever the limit
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        limit: Limit,
    },
    /// What a change reaches: callers and tests
    Impact {
        #[command(flatten)]
        task: Session,
        /// Symbols, sharing the limit; without any, whatever git says has changed
        #[arg(value_name = "NAME")]
        names: Vec<String>,
        /// Compare with where this branch left REF
        #[arg(long, value_name = "REF", conflicts_with = "names")]
        base: Option<String>,
        #[command(flatten)]
        limit: Limit,
    },
    /// Ports, routes and environment variable names
    Surface {
        #[command(flatten)]
        task: Session,
        #[command(flatten)]
        limit: Limit,
    },
    /// Serve the same answers over MCP on stdin and stdout
    Mcp {
        /// Bind to the client workspace instead of a fixed project
        #[arg(long)]
        auto: bool,
        #[arg(long, requires = "auto", hide = true)]
        claude: bool,
    },
    /// Show user-level agent registration and executable location
    Doctor,
    /// Set up the agents used in this project
    Init {
        /// Manage user-level MCP registrations across projects
        #[arg(long, conflicts_with = "root")]
        global: bool,
        /// Only show what would change
        #[arg(long)]
        dry_run: bool,
    },
    /// Undo init and delete the index
    Remove {
        /// Manage user-level MCP registrations across projects
        #[arg(long, conflicts_with = "root")]
        global: bool,
        /// Only show what would change
        #[arg(long)]
        dry_run: bool,
    },
}

fn main() -> ExitCode {
    // The usual message can quote source text, so only the place is printed.
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map(ToString::to_string).unwrap_or_default();
        eprintln!("mapout failed at {place}; please report this");
    }));
    match run(Cli::parse()) {
        Ok(text) => match std::io::stdout().write_all(emit(&text).as_bytes()) {
            // The reader may stop early, as `head` does.
            Err(e) if e.kind() != ErrorKind::BrokenPipe => ExitCode::FAILURE,
            _ => ExitCode::SUCCESS,
        },
        Err(error) => {
            eprintln!("{}", emit(&format!("{error:#}")));
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<String> {
    use init::global::{self, Action};
    match cli.command {
        Command::Init {
            global: true,
            dry_run,
        } => return global::run(Action::Install, dry_run),
        Command::Remove {
            global: true,
            dry_run,
        } => return global::run(Action::Remove, dry_run),
        Command::Doctor => return global::run(Action::Doctor, false),
        Command::Mcp { auto: true, claude } => {
            let fallback = cli.root.or_else(|| {
                let cwd = if claude { client_root() } else { None }
                    .or_else(|| std::env::current_dir().ok())?;
                check_root(&cwd).ok()?;
                Some(discover(&cwd))
            });
            mapout::mcp::serve_auto(std::io::stdin().lock(), std::io::stdout().lock(), fallback)?;
            return Ok(String::new());
        }
        _ => {}
    }
    let is_mcp = matches!(cli.command, Command::Mcp { .. });
    let root = cli.root.filter(|r| !is_mcp || r != Path::new("."));
    let root = match (root, client_root().filter(|_| is_mcp)) {
        (Some(root), _) => root,
        // A session can start in a subfolder.
        (None, Some(dir)) => discover(&dir),
        (None, None) => discover(&std::env::current_dir().context("no current folder")?),
    };
    match cli.command {
        Command::Init { dry_run, .. } => return init::init(&root, dry_run),
        Command::Remove { dry_run, .. } => return init::remove(&root, dry_run),
        _ => check_root(&root)?,
    }
    let mut engine = Engine::for_command(&root)?;
    if !is_mcp && let Ok(dir) = std::env::current_dir() {
        engine.set_folder(&dir);
    }
    match cli.command {
        Command::Map { path, limit, task } => engine.query(
            Request::Map(path.as_deref()),
            task.session.as_deref(),
            limit.limit.unwrap_or(mapout::MAP_LIMIT),
            task.brake,
        ),
        Command::Context {
            query,
            limit,
            task,
            local,
        } => {
            let q = query.join(" ");
            engine.query(
                if local {
                    Request::Local(&q)
                } else {
                    Request::Context(&q)
                },
                task.session.as_deref(),
                limit.limit.unwrap_or(mapout::PACK_LIMIT),
                task.brake,
            )
        }
        Command::Find {
            names,
            hybrid: true,
            session,
            brake,
            limit,
            ..
        } => engine.query(
            Request::Hybrid(&names.join(" ")),
            session.as_deref(),
            limit.limit.unwrap_or(1000),
            brake,
        ),
        Command::Find {
            names,
            nav: true,
            lines,
            body,
            limit,
            ..
        } => mapout::nav::find(
            engine.root(),
            &names,
            body,
            lines.as_deref(),
            limit.limit.unwrap_or(800),
        ),
        Command::Find {
            names,
            session: Some(id),
            pack,
            brake,
            limit,
            ..
        } => engine.find_with_brake(
            &names,
            &id,
            limit.limit.unwrap_or(mapout::PACK_LIMIT),
            pack,
            brake,
        ),
        Command::Find {
            names,
            pack: true,
            limit,
            ..
        } => engine.find_pack(&names, limit.limit.unwrap_or(mapout::PACK_LIMIT)),
        Command::Find {
            names,
            edit: true,
            call_match,
            limit,
            ..
        } => engine.find_edit_matching(
            &names,
            call_match.as_deref(),
            limit.limit.unwrap_or(FindOptions::default_limit(true)),
        ),
        Command::Find {
            names, json: true, ..
        } => Ok(engine.find_json(&names)?.to_string() + "\n"),
        Command::Find {
            names,
            body,
            guesses,
            limit,
            ..
        } => {
            let limit = limit.limit.unwrap_or(FindOptions::default_limit(body));
            let options = FindOptions {
                body,
                guesses,
                limit,
            };
            engine.find_all(&names, options)
        }
        Command::Impact {
            names,
            base,
            limit,
            task,
        } => engine.query(
            Request::Impact(&names, base.as_deref()),
            task.session.as_deref(),
            limit.limit.unwrap_or(mapout::IMPACT_LIMIT),
            task.brake,
        ),
        Command::Surface { limit, task } => engine.query(
            Request::Surface,
            task.session.as_deref(),
            limit.limit.unwrap_or(mapout::SURFACE_LIMIT),
            task.brake,
        ),
        Command::Doctor | Command::Mcp { .. } | Command::Init { .. } | Command::Remove { .. } => {
            engine.serve()?;
            Ok(String::new())
        }
    }
}

/// The project as Claude Code names it, which may start servers elsewhere.
fn client_root() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("CLAUDE_PROJECT_DIR")?);
    dir.is_dir().then_some(dir)
}

/// The nearest folder that is a project, or the current one.
fn discover(from: &Path) -> PathBuf {
    let is_project = |dir: &&Path| dir.join(".mapout").is_dir() || dir.join(".git").exists();
    // A dotfiles repository in HOME does not make every folder below it one project.
    let home = std::env::home_dir();
    // The current folder comes without links, HOME as the user wrote it.
    let real = home.as_ref().and_then(|h| h.canonicalize().ok());
    let is_home = |dir: &Path| [&home, &real].iter().any(|h| h.as_deref() == Some(dir));
    let below_home = from.ancestors().take_while(|dir| !is_home(dir));
    below_home
        .chain(Some(from).filter(|dir| is_home(dir)))
        .find(is_project)
        .unwrap_or(from)
        .into()
}

/// Indexing a whole disk or home folder is never what was meant.
fn check_root(root: &Path) -> Result<()> {
    let root = root
        .canonicalize()
        .with_context(|| format!("no such folder: {}", root.display()))?;
    let home = std::env::home_dir().and_then(|h| h.canonicalize().ok());
    if root.parent().is_none() || Some(&root) == home.as_ref() {
        bail!(
            "{} is not a project; run mapout inside one or pass --root",
            root.display()
        );
    }
    Ok(())
}
