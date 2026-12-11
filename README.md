# OpenGaffer — Server

Authoritative server for **OpenGaffer**, an open-source, multiplayer football
management simulator built on its own data. The long-term goal is a game that
can compete with Football Manager without depending on Sports Interactive's
database or assets.

This repository contains **the server only**: match engine, world state,
catalog and the network layer. The client lives in its own repository
(`opengaffer-client`).

## Status

**Initial skeleton (M0).** There is no game logic yet. The server can speak
protocol v0 over JSONL and answers `system.ping` and `system.echo`:

```bash
cargo run -p gaffer-server
# Hello, OpenGaffer!

cargo run -p gaffer-server -- --transport=stdio
# JSONL server on stdin/stdout
```

## Architecture

```
┌─────────────┐        WSS/JSON        ┌──────────────────────┐
│   Client    │ ─────────────────────► │  gaffer-server       │
│  (TUI/Web)  │ ◄───────────────────── │  auth · lobby · sync │
└─────────────┘   snapshots/events     └──────────┬───────────┘
                                                   │ commands
                                        ┌──────────▼───────────┐
                                        │  gaffer-state        │
                                        │  world · journal     │
                                        │  snapshots · audit   │
                                        └──────────┬───────────┘
                                                   │ simulates
                                        ┌──────────▼───────────┐
                                        │  gaffer-sim          │
                                        │  match engine        │
                                        └──────────────────────┘
```

| crate | responsibility | does not |
|---|---|---|
| `gaffer-core` | shared types, IDs, protocol | IO, network, DB |
| `gaffer-sim` | deterministic match engine | DB, network, clock |
| `gaffer-rules` | pure rules engine over versioned rule sets | IO, network, DB |
| `gaffer-state` | world, commands, events, journal, orchestration | network, DB driver |
| `gaffer-db` | PostgreSQL (sqlx): pool, transactions, migrations | business rules |
| `gaffer-catalog` | ingestion, normalization, ratings, data packs | network at runtime |
| `gaffer-demo` | headless season harness: transfers, league, Liguilla | production server |
| `gaffer-server` | transport, sessions, actors, auth | simulation formulas |

## Requirements

- Stable Rust with **edition 2024** support (1.85 or newer).
- **PostgreSQL** for everything: one database with `control`, `catalog` and
  `world` schemas. Set `DATABASE_URL`; `gaffer-db` (sqlx) applies migrations.

## Database

PostgreSQL is the only storage. Copy `.env.example` to `.env` and set
`DATABASE_URL`. `gaffer-server` applies the embedded migrations at startup and
logs how many were applied; you can also apply them explicitly with `db-check`:

```bash
cp .env.example .env
# edit DATABASE_URL
cargo run -p gaffer-db --bin db-check
# database: ok
cargo run -p gaffer-server -- --transport=stdio
# gaffer-server: database ready, applied 8 new migration(s)
```

## Running

```bash
# Build the whole workspace
cargo build --workspace

# Start the server
cargo run -p gaffer-server

# Start the JSONL transport
cargo run -p gaffer-server -- --transport=stdio

# Play a full demo season with transfers and a Liguilla
cargo run -p gaffer-demo
cargo run -p gaffer-demo -- --seed 7

# Play a three-season career (contracts, youth, training, finances, board)
cargo run -p gaffer-demo -- --seasons 3

# Play it and persist the full career to PostgreSQL
cargo run -p gaffer-demo -- --persist

# Tests (gaffer-db and gaffer-demo need DATABASE_URL)
cargo test --workspace

# Formatting and lints
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

## JSONL transport

`--transport=stdio` reads one JSON envelope per line and writes one response
per line. Protocol v0 currently implements:

- `system.ping` → `{"pong": true}`
- `system.echo` → returns `args` (development helper)

Try it with the fixtures in [`docs/protocol/fixtures/`](docs/protocol/fixtures/):

```bash
printf '%s\n' "$(cat docs/protocol/fixtures/ping.request.json)" \
  | cargo run -q -p gaffer-server -- --transport=stdio
```

The client can send the same file with:

```bash
uv run opengaffer --send ../opengaffer-server/docs/protocol/fixtures/ping.request.json
```

## Repository layout

```
opengaffer-server/
├── Cargo.toml                  # workspace
├── Cargo.lock
├── crates/
│   ├── gaffer-core/            # types and protocol
│   ├── gaffer-sim/             # match engine
│   ├── gaffer-rules/           # pure rules engine
│   ├── gaffer-state/           # world + command orchestration
│   ├── gaffer-db/              # PostgreSQL (sqlx): pool, migrations
│   ├── gaffer-catalog/         # ingestion + ratings + data packs
│   ├── gaffer-demo/            # headless season harness
│   └── gaffer-server/          # server binary
├── catalog/                    # data packs and manifests
└── docs/                       # design documentation
```

## Documentation

Design documentation lives in [`docs/`](docs/README.md). Suggested reading
order (currently in Spanish):

1. [`00-vision.md`](docs/00-vision.md) — what OpenGaffer is and is not.
2. [`01-arquitectura.md`](docs/01-arquitectura.md) — components and stack.
3. [`02-modelo-datos.md`](docs/02-modelo-datos.md) — catalog vs world.
4. [`03-rating-global.md`](docs/03-rating-global.md) — stat calculation.
5. [`04-fuentes-datos.md`](docs/04-fuentes-datos.md) — data sources and licenses.
6. [`05-multijugador.md`](docs/05-multijugador.md) — worlds, seats, sync.
7. [`06-aprendizajes-fm.md`](docs/06-aprendizajes-fm.md) — FM24 technical notes.
8. [`07-roadmap.md`](docs/07-roadmap.md) — milestones and Definition of Done.
9. [`08-legal.md`](docs/08-legal.md) — trademarks, copyright and data.
10. [`09-piramide-mexico.md`](docs/09-piramide-mexico.md) — Mexican football pyramid.
11. [`protocol/v0.md`](docs/protocol/v0.md) — wire protocol v0.

## Principles

- **The server is authoritative.** Clients send intents; they never simulate state.
- **Determinism.** Same seed and same inputs produce the same result.
- **Every change is auditable.** `command_id`, `seq`, journal and snapshots.
- **Data provenance.** Every value carries source, license, method and confidence.
- **No Sports Interactive data or assets.** A user's FM save is imported locally
  and never redistributed.

## Roadmap

The milestone plan lives in [`docs/07-roadmap.md`](docs/07-roadmap.md).
Currently at **M0: repository and skeleton**.

## License

To be defined before publishing.
