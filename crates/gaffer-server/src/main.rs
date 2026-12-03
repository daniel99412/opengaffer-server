use std::env;
use std::process::ExitCode;

use gaffer_server::transport;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();

    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return ExitCode::SUCCESS;
    }

    let transport_name = args.iter().find_map(|arg| arg.strip_prefix("--transport="));

    match transport_name {
        Some("stdio") => match transport::stdio::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("gaffer-server: {error}");
                ExitCode::FAILURE
            }
        },
        Some(other) => {
            eprintln!("gaffer-server: unknown transport {other:?}");
            print_help();
            ExitCode::from(2)
        }
        None if args.is_empty() => {
            println!("Hello, OpenGaffer!");
            println!("Use --transport=stdio to start the JSONL server.");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("gaffer-server: unknown arguments: {}", args.join(" "));
            print_help();
            ExitCode::from(2)
        }
    }
}

fn print_help() {
    println!("Usage: gaffer-server [--transport=stdio]");
    println!();
    println!("With no arguments, prints a greeting and exits.");
}
