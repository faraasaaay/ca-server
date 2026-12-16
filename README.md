# Calcite Server

A GPUI Kit desktop app that manages a self-contained Calcite + Velocity
Minecraft server: set it up from scratch or import an existing folder, start and
stop it, send console commands, manage players, back up and restore the world,
edit every setting, and tail logs.

## What it does

- **Dark theme by default** with a light/dark toggle in the sidebar; all colors
  come from the GPUI Kit semantic theme tokens.
- **Overview** — live CPU %, RAM and disk usage (with progress bars and CPU/RAM
  sparklines), server status and uptime, lag warnings (`Can't keep up!`),
  component readiness, quick actions and the Playit.gg tunnel panel.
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
  both process trees (`taskkill /T /F` on Windows). When the bench is incomplete,
  a banner offers **Set up…** / **Import…** from any page.
- **Console** tails `logs/latest.log` live, auto-scrolls, lets you **Clear log**
  (never truncating Calcite's own `latest.log` while the server runs), and sends
  commands (e.g. `op GRN17`, `save-all`, `say hi`) to Calcite's stdin.
- **Players** — tabbed Online / Operators / Whitelist / Known views with a clean
  player table (avatar, status, short UUID with copy), quick actions
  (Op / Deop / Kick / Ban / Whitelist / Remove / Pardon), confirmation dialogs
  for Kick and Ban, and an inline name field to whitelist or op a player.
- **World** — level name, seed, size, last-modified, difficulty, gamemode, spawn
  protection, `session.lock` state, storage breakdown (region files, world data,
  player data, dimensions) and **backups**: create a zip snapshot, and restore
  one (server must be stopped; current world is swapped safely).
- **Config** — a grouped settings form covering `server.properties` (Server,
  Gameplay, World generation, Security & network, Resource pack & query/RCON)
  and `velocity.toml` (bind, online-mode, forwarding mode, secret file, lobby,
  try). Shows **Unsaved changes**, **Reset** and **Save changes**, and keeps
  Velocity's lobby port in sync when the server port changes (with a warning if
  they ever mismatch).
- **Logs** — split view: pick any captured or Calcite rotated log file, refresh
  it, and clear the console log.
- **Playit.gg setup guide** — a guided dialog explaining the current tunnel
  state, the claim steps, and whether the secret file
  (`%LOCALAPPDATA%\playit_gg\playit.toml`) was found; offers **Run Set up…** or
  **Start tunnel** as appropriate.

The release executable is a Windows GUI (no console window opens). Child
processes are spawned with `CREATE_NO_WINDOW` so nothing flashes a terminal.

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
  console commands, world inspection, backup/restore, log clear/tail, player
  parsing. Unit-tested with `cargo test --lib`.
- `src/metrics.rs` — pure-`std` CPU/RAM/disk sampler (one persistent PowerShell
  loop on Windows) with a bounded history ring for sparklines.
- `src/bench.rs` — state and background lifecycle workers bridging the backend
  and the UI (channels, 750 ms poll loop, shared bench handle, player actions).
- `src/main.rs` — GPUI Kit view: dark theme, sidebar navigation, header actions,
  and the Overview / Console / Players / World / Config / Logs pages.
- `src/lib.rs` — library target for tests (`backend`, `bench`, `metrics`).
