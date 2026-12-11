# Fuentes locales para el pipeline real

Este directorio guarda **fixtures descargados**, nunca respuestas de red en
tiempo de build o de test. El importador lee archivos locales y no hace
peticiones HTTP.

## Layout

```
catalog/sources/
  sample/
    openfootball.json   # competición, clubes y partidos
    wikidata.json       # entidades (QID, labels, claims)
```

`openfootball.json` y `wikidata.json` son los nombres fijos que buscan los
adapters. Para un dataset completo, apunta `--source` a otra carpeta con esos
mismos dos archivos.

## Formato `openfootball.json`

Extensión local del formato de [OpenFootball](https://github.com/openfootball):
se conserva `matches[]` con `date`, `team1`, `team2` y `score.ht/ft`, y se
agregan `competition` y `clubs` para poder construir un pack completo sin otra
fuente de identidad.

```json
{
  "name": "Liga MX 2024/25",
  "season": "2024/25",
  "retrieved_at": "2026-01-01T00:00:00Z",
  "competition": {
    "name": "Liga MX",
    "short_name": "LIGA MX",
    "slug": "liga_mx",
    "tier": 1,
    "kind": "league"
  },
  "clubs": [
    {
      "name": "CF América",
      "short_name": "América",
      "city": "Ciudad de México",
      "wikidata": "Q459090"
    }
  ],
  "matches": [
    {
      "round": "Apertura, Matchday 2",
      "date": "2024-07-13",
      "team1": "CF Monterrey",
      "team2": "Cruz Azul",
      "score": { "ht": [0, 2], "ft": [0, 4] }
    }
  ]
}
```

Reglas que valida el adapter:

- `competition.slug`, `name` y `tier >= 1`.
- Al menos un club y un partido.
- Nombres de club únicos y `wikidata` con forma de QID.
- Fechas `YYYY-MM-DD`, equipos existentes y `team1 != team2`.

## Formato `wikidata.json`

Filas con la misma forma que devuelve `wbgetentities`: `id`, `labels` y
`claims`. El adapter entiende los snaks `wikibase-item`, `time`, `quantity` y
`string` que usa el pipeline.

Propiedades que consume hoy:

| propiedad | uso |
|---|---|
| `P31` | clasificar clubes (`Q476028` = club de fútbol) |
| `P17` | país del club |
| `P18` | no se usa |
| `P19` | no se usa |
| `P27` | nacionalidad de la persona |
| `P54` | club de la persona (resolución de IDs) |
| `P118` | liga del club |
| `P159` | ciudad sede del club (fallback) |
| `P413` | posición de la persona |
| `P569` | fecha de nacimiento |
| `P2048` | estatura (cm o m) |

## Reproducir el pack

```bash
cargo run -p gaffer-catalog --bin build-real-pack -- \
  --source catalog/sources/sample \
  --out catalog/real
```

Salida esperada del fixture de muestra: 4 naciones, 1 competición, 6 clubes,
6 equipos, 10 personas, 10 contratos y 10 ratings.

## Fixture de muestra

`sample/` es una prueba de pipeline, no el dataset completo:

- 6 clubes de Liga MX y 16 partidos reales de la temporada 2024/25 tomados del
  dataset abierto de OpenFootball.
- 10 futbolistas con QID, fecha de nacimiento, nacionalidad, posición y
  estatura reales de Wikidata.
- No se copiaron descripciones, escudos, kits ni tablas masivas.
- Las membresías club-jugador son un subconjunto estable para probar la
  resolución de IDs; no representan plantillas actuales.
- Ratings, presupuestos, salarios, duración de contrato y pie hábil son
  **estimaciones deterministas** de OpenGaffer, marcadas como tales en
  `provenance`.

## Licencias

- Los datos factuales de Wikidata están bajo **CC0-1.0**.
- OpenFootball publica cada dataset con su propia licencia; revisa el
  repositorio de origen antes de redistribuir un snapshot.
- El fixture de muestra fue escrito para OpenGaffer y se publica como CC0-1.0.
- Si no conoces la licencia de un archivo, no lo agregues aquí.
