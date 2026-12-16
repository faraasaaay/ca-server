# Calcite Control

A GPUI Kit desktop app that manages a self-contained Calcite + Velocity
Minecraft server bench: set it up from scratch, start/stop/restart it, edit
config, watch the console, and see players.

## What it does

- **Set up…** downloads Calcite (Windows x64 zip), Velocity (latest build from
  the PaperMC API), Geyser, Floodgate and the Playit.gg daemon into
  `%LOCALAPPDATA%\CalciteControl\calcite-bench`, generates the shared
  forwarding secret, and writes `velocity.toml`, `server.properties`,
  `calcite.properties` and `eula.txt`.
- **Import…** copies an existing bench folder (laid out like `D:\Movies\calcite`:
  `jdk25/`, `mc-test/calcite`, `mc-test/velocity`, `playit/`, and the paired
  `forwarding.secret`/`velocity.toml`/`calcite.properties`) into the app's bench
  folder instead of downloading. Nothing in the source folder is moved or
  modified; files already in the bench are overwritten so a re-import refreshes
  it, and missing configs are filled in.
- **Start / Stop / Restart** launch the bench directly (no PowerShell script):
  Calcite on `127.0.0.1:25566`, waits for its port, then Velocity on port `25565`.
  Stop kills both process trees (`taskkill /T /F` on Windows).
- **Start tunnel / Stop tunnel** runs the Playit.gg daemon (`playitd.exe`) with
  the claimed agent secret at `%LOCALAPPDATA%\playit_gg\playit.toml`; its log is
  written to `logs/playit.log`. The tunnel must be claimed once before starting:
  run the Playit app once or run `playitd.exe` and follow the claim link.
- **Config** edits the Velocity bind address, server MOTD and max players.
- **Logs** shows the live tail of Calcite's `logs/latest.log` (or the app-captured
  `logs/calcite.log`).
- **Players** lists online players (parsed from the live log) and all cached
  players from `usercache.json`.

The bench is fully app-owned; nothing from `D:\Movies\calcite` is required.

## Development

`cargo check` / `cargo test` are for local verification only. Heavy Windows
builds run in GitHub Actions: see `.github/workflows/windows.yml` (check, tests,
release build, artifact upload).

Local check with a workspace-local target dir:

```powershell
$env:CARGO_TARGET_DIR = "D:\projects\my-gpui-app\target"
cargo check --all-targets
cargo test --lib
```

## Layout

- `src/backend.rs` — plain-`std` backend: HTTP downloads (via `curl`), zip
  extraction, properties/TOML parsing, config generation, process lifecycle,
  log tailing, player parsing. Unit-tested with `cargo test --lib`.
- `src/bench.rs` — state and background lifecycle workers bridging the backend
  and the UI (channels, poll-once-per-750ms loop, shared bench handle).
- `src/main.rs` — GPUI Kit view: header with status + Start/Stop/Restart/Set up,
  tabbed pages (Overview, Config, Players, Logs), status bar.
- `src/lib.rs` — library target for tests.
