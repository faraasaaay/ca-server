# Calcite Server

A GPUI Kit desktop app that manages a self-contained Calcite + Velocity
Minecraft server: set it up from scratch or import an existing folder, start and
stop it, send console commands, manage players, back up the world, edit configs
and tail logs.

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
  modified.
- **Start / Stop / Restart** launch the bench directly: Calcite on
  `127.0.0.1:25566`, waits for its port, then Velocity on port `25565`. Stop kills
  both process trees (`taskkill /T /F` on Windows).
- **Start tunnel / Stop tunnel** runs the Playit.gg daemon (`playitd.exe`) with
  the claimed agent secret at `%LOCALAPPDATA%\playit_gg\playit.toml`; its log is
  written to `logs/playit.log`. The tunnel must be claimed once before starting.
- **Console** tails `logs/latest.log` live, auto-scrolls, and sends server
  commands (e.g. `op GRN17`, `save-all`, `say hi`) to Calcite's stdin.
- **Players** lists online players with **Op / Kick / Ban** actions, plus
  operators (`ops.json`), whitelist (`whitelist.json`) and cached players
  (`usercache.json`).
- **World** shows world size / difficulty / gamemode and back ups the world
  folder to `backups/world-YYYYMMDD-HHMMSS.zip`.
- **Config** edits the Velocity bind address, MOTD, max players, difficulty,
  gamemode, view/simulation distance, online mode, whitelist and hardcore.
- **Logs** lists the app-captured and Calcite rotated log files.
- **Overview** shows status, uptime, player count, world size, lag warnings
  (`Can't keep up!`), component readiness and the tunnel.

Start/finish: the release executable is a Windows GUI (no console window opens).
Child processes are spawned with `CREATE_NO_WINDOW` so nothing flashes a terminal.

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
  console commands, world backup, log tailing, player parsing. Unit-tested with
  `cargo test --lib`.
- `src/bench.rs` — state and background lifecycle workers bridging the backend
  and the UI (channels, 750 ms poll loop, shared bench handle).
- `src/main.rs` — GPUI Kit view: sidebar navigation, header actions, and the
  Overview / Console / Players / World / Config / Logs pages.
- `src/lib.rs` — library target for tests.
