//! CLI entry point for the OpenGaffer season demo.

use std::process::ExitCode;

use gaffer_demo::{DemoConfig, render, run_demo};

fn main() -> ExitCode {
    let config = match parse_args() {
        Ok(config) => config,
        Err(reason) => {
            eprintln!("gaffer-demo: {reason}");
            eprintln!("usage: gaffer-demo [--seed N] [--clubs N]");
            return ExitCode::from(2);
        }
    };

    match run_demo(config) {
        Ok(report) => {
            print!("{}", render(&report));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("gaffer-demo: {error}");
            ExitCode::from(1)
        }
    }
}

fn parse_args() -> Result<DemoConfig, String> {
    let mut config = DemoConfig::default();
    let mut args = std::env::args().skip(1);

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--seed" => {
                let value = args.next().ok_or("--seed needs a value")?;
                config.seed = value
                    .parse()
                    .map_err(|_| format!("invalid seed `{value}`"))?;
            }
            "--clubs" => {
                let value = args.next().ok_or("--clubs needs a value")?;
                config.clubs = value
                    .parse()
                    .map_err(|_| format!("invalid club count `{value}`"))?;
            }
            "--help" | "-h" => {
                println!("usage: gaffer-demo [--seed N] [--clubs N]");
                println!("  --seed N    master seed (default 42)");
                println!("  --clubs N   number of clubs, 8..=20 (default 18)");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }

    Ok(config)
}
