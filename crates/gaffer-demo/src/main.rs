//! CLI entry point for the OpenGaffer career demo.

use std::process::ExitCode;

use gaffer_db::Database;
use gaffer_demo::{DemoConfig, create_world, persist_season, render_career, run_career};

/// Parsed command line.
struct Cli {
    /// Career generation settings.
    config: DemoConfig,
    /// Write the first season into PostgreSQL instead of only printing it.
    persist: bool,
    /// Create a fresh, unplayed world instead of playing a career.
    create_world: bool,
    /// Optional existing world id to persist into.
    world_id: Option<String>,
}

fn main() -> ExitCode {
    let cli = match parse_args() {
        Ok(cli) => cli,
        Err(reason) => {
            eprintln!("gaffer-demo: {reason}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("gaffer-demo: cannot start async runtime: {error}");
            return ExitCode::from(1);
        }
    };

    runtime.block_on(run(cli))
}

async fn run(cli: Cli) -> ExitCode {
    if cli.create_world {
        create_unplayed_world(cli).await
    } else if cli.persist {
        persist(cli).await
    } else {
        render_only(cli.config)
    }
}

fn render_only(config: DemoConfig) -> ExitCode {
    match run_career(config) {
        Ok(career) => {
            print!("{}", render_career(&career));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("gaffer-demo: {error}");
            ExitCode::from(1)
        }
    }
}

async fn persist(cli: Cli) -> ExitCode {
    let database = match Database::connect_from_env().await {
        Ok(database) => database,
        Err(error) => {
            eprintln!("gaffer-demo: {error}");
            return ExitCode::from(1);
        }
    };

    match persist_season(&database, cli.config, cli.world_id).await {
        Ok(summary) => {
            print!("{}", summary.render());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("gaffer-demo: {error}");
            ExitCode::from(1)
        }
    }
}

async fn create_unplayed_world(cli: Cli) -> ExitCode {
    let database = match Database::connect_from_env().await {
        Ok(database) => database,
        Err(error) => {
            eprintln!("gaffer-demo: {error}");
            return ExitCode::from(1);
        }
    };

    match create_world(&database, cli.config, cli.world_id).await {
        Ok(summary) => {
            print!("{}", summary.render());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("gaffer-demo: {error}");
            ExitCode::from(1)
        }
    }
}

const USAGE: &str = "usage: gaffer-demo [--seed N] [--clubs N] [--seasons N] [--persist | --create-world] [--world-id ID]";

fn parse_args() -> Result<Cli, String> {
    let mut cli = Cli {
        config: DemoConfig::default(),
        persist: false,
        create_world: false,
        world_id: None,
    };
    let mut args = std::env::args().skip(1);

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--seed" => {
                let value = args.next().ok_or("--seed needs a value")?;
                cli.config.seed = value
                    .parse()
                    .map_err(|_| format!("invalid seed `{value}`"))?;
            }
            "--clubs" => {
                let value = args.next().ok_or("--clubs needs a value")?;
                cli.config.clubs = value
                    .parse()
                    .map_err(|_| format!("invalid club count `{value}`"))?;
            }
            "--seasons" => {
                let value = args.next().ok_or("--seasons needs a value")?;
                let seasons: usize = value
                    .parse()
                    .map_err(|_| format!("invalid season count `{value}`"))?;
                if !(1..=10).contains(&seasons) {
                    return Err(format!(
                        "season count must be between 1 and 10, got {seasons}"
                    ));
                }
                cli.config.seasons = seasons;
            }
            "--persist" => cli.persist = true,
            "--create-world" | "--persist-unplayed" => cli.create_world = true,
            "--world-id" => {
                let value = args.next().ok_or("--world-id needs a value")?;
                cli.world_id = Some(value);
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                println!("  --seed N       master seed (default 42)");
                println!("  --clubs N      number of clubs, 8..=20 (default 18)");
                println!("  --seasons N    number of seasons, 1..=10 (default 3)");
                println!("  --persist      play the career and write every season into PostgreSQL");
                println!(
                    "  --create-world create a fresh unplayed world: clubs, players, contracts and"
                );
                println!(
                    "                 an Apertura round-robin schedule, with no results or standings"
                );
                println!("                 (alias: --persist-unplayed)");
                println!(
                    "  --world-id ID  reuse an existing 26-character world id (needs --persist or --create-world)"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }

    if cli.persist && cli.create_world {
        return Err("--persist and --create-world are mutually exclusive".to_owned());
    }

    if cli.world_id.is_some() && !cli.persist && !cli.create_world {
        return Err("--world-id requires --persist or --create-world".to_owned());
    }

    Ok(cli)
}
