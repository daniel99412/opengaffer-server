//! Builds the demo data pack and writes it to disk.
//!
//! ```text
//! cargo run -p gaffer-catalog --bin build-seed -- --seed 42 --out catalog/seed
//! ```

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use gaffer_catalog::{DEFAULT_SEED, build_demo_pack, write_demo_pack};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("build-seed: {message}");
            ExitCode::from(2)
        }
    }
}

struct Options {
    seed: u64,
    out: PathBuf,
}

fn run() -> Result<(), String> {
    let Some(options) = parse_args()? else {
        return Ok(());
    };

    let pack = build_demo_pack(options.seed);
    pack.validate_rules().map_err(|error| error.to_string())?;
    write_demo_pack(&pack, &options.out).map_err(|error| error.to_string())?;

    let counts = &pack.manifest.counts;
    println!(
        "built {} from seed {}",
        pack.manifest.name, pack.manifest.seed
    );
    println!("  nations:      {}", counts.nations);
    println!("  competitions: {}", counts.competitions);
    println!("  clubs:        {}", counts.clubs);
    println!("  teams:        {}", counts.teams);
    println!("  people:       {}", counts.people);
    println!("  contracts:    {}", counts.contracts);
    println!("  ratings:      {}", counts.ratings);
    println!("  checksum:     {}", pack.manifest.checksum);
    println!("wrote pack to {}", options.out.display());

    Ok(())
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut seed = DEFAULT_SEED;
    let mut out = PathBuf::from("catalog/seed");
    let mut args = env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => {
                let value = args.next().ok_or("--seed requires a value")?;
                seed = parse_seed(&value)?;
            }
            "--out" => {
                let value = args.next().ok_or("--out requires a value")?;
                out = PathBuf::from(value);
            }
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            other => {
                if let Some(value) = other.strip_prefix("--seed=") {
                    seed = parse_seed(value)?;
                } else if let Some(value) = other.strip_prefix("--out=") {
                    out = PathBuf::from(value);
                } else {
                    return Err(format!("unknown argument `{other}`"));
                }
            }
        }
    }

    Ok(Some(Options { seed, out }))
}

fn parse_seed(value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("invalid seed `{value}`: expected an unsigned integer"))
}

fn print_help() {
    println!("Usage: build-seed [--seed <u64>] [--out <dir>]");
    println!();
    println!("  --seed <u64>   Generator seed (default: {DEFAULT_SEED}).");
    println!("  --out <dir>    Output directory (default: catalog/seed).");
    println!("  -h, --help     Print this help.");
}
