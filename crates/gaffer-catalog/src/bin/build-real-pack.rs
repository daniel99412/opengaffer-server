//! Builds a real-data pack from local open-source fixtures.
//!
//! ```text
//! cargo run -p gaffer-catalog --bin build-real-pack -- \
//!     --source catalog/sources/sample --out catalog/real
//! ```

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use gaffer_catalog::{DEFAULT_SEED, build_real_pack, load_real_sources, write_data_pack};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("build-real-pack: {message}");
            ExitCode::from(2)
        }
    }
}

struct Options {
    source: PathBuf,
    out: PathBuf,
    seed: u64,
}

fn run() -> Result<(), String> {
    let Some(options) = parse_args()? else {
        return Ok(());
    };

    let sources = load_real_sources(&options.source).map_err(|error| error.to_string())?;
    let pack = build_real_pack(&sources, options.seed).map_err(|error| error.to_string())?;
    write_data_pack(&pack, &options.out).map_err(|error| error.to_string())?;

    let counts = &pack.manifest.counts;
    println!(
        "built {} from seed {} (source {})",
        pack.manifest.name,
        pack.manifest.seed,
        options.source.display()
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
    let mut source = PathBuf::from("catalog/sources/sample");
    let mut out = PathBuf::from("catalog/real");
    let mut seed = DEFAULT_SEED;
    let mut args = env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--source" => {
                let value = args.next().ok_or("--source requires a value")?;
                source = PathBuf::from(value);
            }
            "--out" => {
                let value = args.next().ok_or("--out requires a value")?;
                out = PathBuf::from(value);
            }
            "--seed" => {
                let value = args.next().ok_or("--seed requires a value")?;
                seed = parse_seed(&value)?;
            }
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            other => {
                if let Some(value) = other.strip_prefix("--source=") {
                    source = PathBuf::from(value);
                } else if let Some(value) = other.strip_prefix("--out=") {
                    out = PathBuf::from(value);
                } else if let Some(value) = other.strip_prefix("--seed=") {
                    seed = parse_seed(value)?;
                } else {
                    return Err(format!("unknown argument `{other}`"));
                }
            }
        }
    }

    Ok(Some(Options { source, out, seed }))
}

fn parse_seed(value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("invalid seed `{value}`: expected an unsigned integer"))
}

fn print_help() {
    println!("Usage: build-real-pack [--source <dir>] [--out <dir>] [--seed <u64>]");
    println!();
    println!("  --source <dir>  Directory with openfootball.json and wikidata.json");
    println!("                  (default: catalog/sources/sample).");
    println!("  --out <dir>     Output directory (default: catalog/real).");
    println!("  --seed <u64>    Estimation seed (default: {DEFAULT_SEED}).");
    println!("  -h, --help      Print this help.");
}
