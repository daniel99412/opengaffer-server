# 01 — Arquitectura

## Vista general

```
┌─────────────┐        WSS/JSON        ┌──────────────────────┐
│  Cliente    │ ─────────────────────► │  gaffer-server       │
│  (TUI/Web)  │ ◄───────────────────── │  auth · lobby · sync │
└─────────────┘   snapshots/eventos    └──────────┬───────────┘
                                                   │ comandos
                                        ┌──────────▼───────────┐
                                        │  gaffer-state        │
                                        │  mundo · journal     │
                                        │  snapshots · audit   │
                                        └──────────┬───────────┘
                                                   │ simula
                                        ┌──────────▼───────────┐
                                        │  gaffer-sim          │
                                        │  motor de partido    │
                                        └──────────────────────┘
```

## Componentes

| componente | responsabilidad | no hace |
|---|---|---|
| **catálogo** | datos de referencia versionados (clubes, personas, reglas) | no guarda estado de partida |
| **gaffer-state** | mundo, temporada, tabla, finanzas, journal, snapshots, audit | no hace red |
| **gaffer-rules** | motor de reglas puro sobre rulesets versionados | no toca DB ni red |
| **gaffer-db** | Postgres (sqlx): pool, transacciones, migraciones | no contiene reglas de negocio |
| **gaffer-sim** | simula un partido | no toca DB ni red |
| **gaffer-server** | auth, sesiones, lobby, sync, rate limit | no simula ni escribe DB directo |
| **cliente** | render, input, predicción visual | no modifica estado |

## Stack recomendado

- **Rust** para `gaffer-sim`, `gaffer-rules`, `gaffer-state`, `gaffer-server`.
  - `tokio` + `axum` (WebSocket), `serde`, `sqlx` + **PostgreSQL**,
    `tracing`, `sha2`, `zstd`.
- **Almacenamiento**: una sola base **PostgreSQL** para todo. No hay SQLite por
  mundo ni una DB por partida: los mundos comparten instancia y se aíslan por
  `world_id` dentro del esquema `world`.
- **Cliente inicial**: TUI en Python/Textual (rápido de iterar) o Rust + `ratatui`.
  - Regla: el cliente solo habla el protocolo; no abre la DB.

### ¿Por qué no un solo binario?

- El motor se prueba sin red ni DB.
- El servidor no arrastra el motor a su espacio de fallas.
- Puedes correr `gaffer-sim` en lote para calibrar.
- El día que quieras web/móvil, solo hablan el protocolo.

## Repositorio propuesto

```
opengaffer/
├── Cargo.toml                # workspace
├── crates/
│   ├── gaffer-core/          # tipos compartidos (IDs, dominio)
│   ├── gaffer-sim/           # motor de partido
│   ├── gaffer-rules/         # motor de reglas puro (rulesets JSONB → decisiones)
│   ├── gaffer-state/         # mundo + orquestación de comandos
│   ├── gaffer-db/            # Postgres (sqlx): pool, transacciones, migraciones
│   ├── gaffer-server/        # red
│   └── gaffer-catalog/       # ingesta + ratings + data packs
├── clients/
│   └── tui/                  # cliente (Python o Rust)
├── catalog/
│   └── data/                 # data packs (no versionar binarios grandes)
├── docs/
└── tools/
```

Las migraciones ya no viven en `catalog/migrations/`: son de `crates/gaffer-db/migrations` y `gaffer-server` las aplica al arrancar (antes de servir requests) cuando `DATABASE_URL` conecta. `gaffer-db` también las expone para `db-check` y tests; `gaffer-db::run_embedded_migrations` devuelve cuántas se aplicaron.

## Flujo de un comando

1. Cliente envía `{id, cmd, command_id, expected_version, params}`.
2. Servidor valida auth, sesión, asiento y rate limit.
3. `gaffer-state` toma un advisory lock de Postgres por mundo
   (`pg_advisory_xact_lock`) —o queda serializado por el actor del mundo— y abre
   la transacción.
4. Dedupe por `command_id` (si ya existe, devuelve resultado).
5. Valida `expected_version` (si no, `conflict` con estado actual).
6. Aplica la mutación.
7. Si hay partidos, llama a `gaffer-sim` (batch).
8. Escribe `seq`, eventos/journal, audit y `commands` en la **misma**
   transacción.
9. `COMMIT` y **después** responde.
10. Broadcast de eventos a los clientes conectados.

## Flujo de reconexión

1. Cliente reconecta con `sync.resume {last_seq}`.
2. Si el journal cubre `last_seq`: manda delta de eventos.
3. Si no: manda `snapshot {seq, state, checksum}` + eventos posteriores.
4. Cliente descarta su estado y aplica; verifica checksum.

## Separación catálogo / mundo

Una sola base Postgres con tres esquemas:

- **`control`**: cuentas, sesiones, mundos y leases.
- **`catalog`**: referencia inmutable por versión (clubes, personas, ratings y
  `rule_sets`). Se construye desde fuentes y se publica con checksum.
- **`world`**: estado mutable, indexado por `world_id` (temporadas, fixtures,
  resultados, tablas, contratos, finanzas, comandos, eventos, snapshots).

Reglas de competición versionadas:

- `catalog.rule_sets` guarda cada versión como fila JSONB (inmutable al
  publicarse).
- Un mundo **pinea/copia** la versión que usa en `world.world_rule_sets`.
- Cada `world.competition_editions` referencia el ruleset pineado.
- Actualizar reglas crea una **nueva versión** que aplica a ediciones futuras,
  no a las que ya están en curso.

Esto permite:
- Mundos con distintas reglas o países sin duplicar jugadores.
- Actualizar el catálogo sin romper mundos existentes.
- Aislar el estado mutable de un mundo por `world_id` sin arrastrar la
  referencia.

## Decisión: almacenamiento

**PostgreSQL desde el día 1.** Una base, tres esquemas (`control`, `catalog`,
`world`). `gaffer-db` (sqlx) es la única capa que habla con la base; `gaffer-state`
orquesta comandos y `gaffer-sim`/`gaffer-rules` no tocan la DB.

## Estrategia de pruebas

| nivel | qué prueba | herramienta |
|---|---|---|
| unitario | reglas, ratings, fechas, tabla | Rust tests |
| motor | calibración y determinismo | set dorado + distribuciones |
| estado | journal, snapshot, replay, idempotencia | tests de durabilidad |
| servidor | WS, auth, sync, 2+ clientes | integración tokio |
| caos | crash, duplicados, reconexión | inyección de fallas |
| end-to-end | temporada completa | script de simulación |

## Decisiones abiertas (para ti)

- ¿Cliente inicial en Python/Textual o Rust/ratatui?
- ¿Un país en v1: México o Inglaterra?
- ¿Ritmo por defecto: asíncrono o programado?
