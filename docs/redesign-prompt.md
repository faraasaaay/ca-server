# Prompt: redesign the Calcite Server (GPUI Kit) desktop app UI

You are working on **`D:\projects\my-gpui-app`**, a Rust desktop app built with
**GPUI Kit 1.0.0** (`gpui-kit = "1"`, Rust edition 2024, Windows target). It
controls a self-contained Minecraft server bench (Calcite 26.3 server +
Velocity proxy + Playit.gg tunnel).

## Repo facts you must respect

- Package/binary name: `calcite-server` (do not rename). Binary target
  `src/main.rs`, library target `src/lib.rs`.
- Files: `src/backend.rs` (~1900 lines, pure `std`, unit tested), `src/bench.rs`
  (~700 lines, state + background workers + mpsc channel), `src/main.rs`
  (~1200 lines, all UI), `src/lib.rs` (re-exports `backend`, `bench`).
- **Do not add new crates.** Only `gpui-kit = "1"` may be depended on. Note:
  `sysinfo 0.31.4` is already in `Cargo.lock` as a transitive dependency; do NOT
  add it as a direct dependency (network/offline constraints, and the solution
  must work with the existing lockfile). Use `std` only — or, if you really need
  CPU/RAM/disk numbers, gather them with `std` + Windows commands / files (see
  "Metrics" below) — no new dependencies.
- **Do NOT run `cargo build` or `cargo run`** (heavy build; the user forbids
  local builds). You MAY run:
  - `cargo check --all-targets` with `$env:CARGO_TARGET_DIR = "D:\projects\my-gpui-app\target"`
  - `cargo test --lib`
  The real Windows release build happens in GitHub Actions
  (`.github/workflows/windows.yml`, artifact `calcite-server-windows-x64`).
- Do not touch `.github/workflows/windows.yml` names or `Cargo.toml` package name.
- README is at `README.md`.
- App is `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in
  `src/main.rs` (release = GUI, no console). Child processes are spawned with
  `CREATE_NO_WINDOW` via `backend::hide_console`. Keep both.
- Unit tests: `cargo test --lib` — **17 tests currently pass**; keep them passing
  and add tests for new pure logic.

## Real UI stack facts (verified in the locally vendored crate sources)

Crates are unpacked under
`D:\rust\cargo\registry\src\index.crates.io-1949cf8c6b5b557f\`:
`gpui-kit-1.0.0`, `gpui-component-1.0.0`, `gpui-base-1.0.0`, `gpui-0.3.0`,
`gpui-kit-assets-1.0.0`, `sysinfo-0.31.4`. **Read the actual source before
calling any method; do not guess APIs.**

Key facts:
- Entry point:
  ```rust
  gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
      gpui_kit::init(cx);            // calls gpui_component::init
      gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| CalciteApp::new(window, cx)))
          .detach_and_log_err(cx);
  });
  ```
  `gpui_kit::open_window` wraps the view in `gpui_base::Root`.
- **Theme**: `gpui_component::theme::init(cx)` calls
  `Theme::change(ThemeMode::Light, None, cx)` — the app is currently **stuck in
  the LIGHT theme**, which is the user's #1 complaint ("has no color, I need a
  dark theme"). Switch it with:
  ```rust
  use gpui_kit::component::theme::{Theme, ThemeMode};
  Theme::change(ThemeMode::Dark, None, cx);
  ```
  (call after `gpui_kit::init(cx)`). Theme tokens come from `cx.theme()`
  (`ActiveTheme` trait, in `gpui_kit::component`): e.g. `background`,
  `foreground`, `muted`, `muted_foreground`, `border`, `primary`,
  `primary_foreground`, `sidebar`, `sidebar_foreground`, `accent`, `danger`,
  `success`, `warning`, `info`, `card` does NOT exist (use `group_box` or
  `background`/`secondary`), `muted_foreground`, `ring`, `radius`, etc. Look at
  `ThemeColor` in `gpui-component-1.0.0\src\theme\theme_color.rs` for the full
  field list. **Never hard-code hex/rgb colors** — always `cx.theme().<token>`.
- Components used so far (all in `gpui_kit::component::<module>`):
  - `button::{Button, ButtonVariants}`: `Button::new(id).label(..).small()/.outline()/.ghost()/.primary()/.danger().disabled(bool).icon(IconName::X).selected(bool).on_click(handler)`.
    `Selectable::selected(bool)` gives the selected visual style (import
    `gpui_kit::component::Selectable`); `Disableable`; `Sizable`. `Button::new`
    takes `impl Into<ElementId>` — a `String` works; a `(&str, String)` tuple
    does NOT (only `(&str, u32|u64|usize|EntityId)` etc.).
  - `badge::Badge`: `Badge::new().child(..).color(cx.theme().success)`; `.dot()`, `.icon(..)`, `.count(n)`, `.small()`/`.xsmall()` (Sizable).
  - `input::{Input, InputState}`: `InputState::new(window, cx).placeholder(..).default_value(..)`; `Input::new(&state)`; `state.read(cx).value()`; `state.set_value("", window, cx)`; `state.update(cx, |s, cx| ...)`; `Input::new(&state).w_full()`.
  - `label::Label`: `Label::new("text")`; `Label::secondary(..)` adds a muted suffix to the SAME label (takes an argument) — most body text is currently `div().text_sm().text_color(cx.theme().muted_foreground)`.
  - `switch::Switch`: `Switch::new(id).label(..).checked(bool).on_change(cx.listener(|this, &bool, _, cx| { ... }))`.
  - `tab::{Tab, TabBar}` — `TabBar::new(id).segmented().selected_index(n).children(..)`; `Tab::new().label(..).on_click(..)`. (currently unused after the redesign — sidebar replaced tabs)
  - `status_bar::StatusBar`: `.left(el).right(el)`.
  - `scroll::ScrollableElement` trait for `.overflow_y_scrollbar()`; plain
    `.overflow_y_scroll()` + `.track_scroll(&ScrollHandle)` + `handle.scroll_to_bottom()` (used for the console auto-scroll; `Scrollable` wraps with its own internal handle so `track_scroll` is NOT available on it).
  - `WindowExt` (import `gpui_kit::component::WindowExt`): `window.open_dialog(cx, |dialog, _, app| dialog.title(..).child(..).footer(..))`, `window.close_dialog(cx)`.
    `window.open_alert_dialog(cx, |alert, _, _| ...)`.
  - Layout helpers: `gpui_kit::component::{h_flex, v_flex}` and `StyledExt` (`div().v_flex()/.h_flex()`); `Sizable` for `.small()/.xsmall()/.large()`;
    rem-based spacing `p_4`, `gap_2`, `px_5`, `w_56`, `size_2`, `rounded_md`, `rounded_lg`, `text_sm`, `text_lg`, `text_2xl`, `font_semibold`, `font_medium` (verified to compile).
  - `IconName` (from `gpui_kit::component`): component icon bundle includes e.g.
    `Globe, LayoutDashboard, SquareTerminal, CircleUser, Settings, Settings2, FileText, File, Folder, FolderOpen, HardDrive, Play, Square, RotateCw, RefreshCw, LoaderCircle, CircleCheck, CircleAlert, CircleX, Plus, User, Network, Copy, Calendar, Map, Star, Eye`.
    NOT in the default bundle: `Activity, Power, Shield, Save, Trash, Clock, Zap` (don't use them). Verify any name against `gpui-kit-assets-1.0.0\default-icons.txt`
    (each `icons/x.svg` becomes `IconName::X` PascalCase, e.g. `layout-dashboard` → `IconName::LayoutDashboard`).
  - `FluentBuilder` (`gpui_kit::prelude::FluentBuilder as _`) for `.when(cond, |x| ...)`, `.when_some(opt, |x, v| ...)`.
  - `ActiveTheme as _`, `Sizable as _`, `Disableable as _`, `Selectable as _`, `StyledExt as _`, `WindowExt as _` are extension traits — import them.
  - **No `Progress` bar used yet**: `gpui_kit::component::progress::{Progress, ProgressCircle}` exists: `Progress::new(id).value(f32 0..100).color(hsla)`; `ProgressCircle::new(id).value(f32).color(..)`.
  - No charts: `gpui_kit::component::chart::{AreaChart, BarChart, LineChart, PieChart, RadarChart}` exists (inspect its API if you want a sparkline).
  - `Chart`/`plot` exist but are optional.

## Current product behavior (backend API you can call from `bench`)

`BenchState` (in `src/bench.rs`) exposes:
- state fields: `phase: Phase` (`NeedsSetup|Stopped|SettingUp|Starting|Running|Stopping|Failed`, `.label()`, `.is_busy()`, `.is_running()`), `error: Option<String>`, `setup_step/setup_detail`, `console: Arc<str>`, `players_online: Vec<OnlinePlayer>`, `players_known: Vec<CachedPlayer>`, `server_properties: Option<Properties>`, `velocity: Option<VelocityConfig>`, `tunnel_phase: TunnelPhase` (`NotInstalled|NeedsClaim|Stopped|Starting|Running|Stopping|Failed`), `tunnel_error`, `started_at: Option<Instant>`, `world_bytes: u64`, `world_modified: Option<SystemTime>`, `ops`, `whitelist`, `backups: Vec<String>` (zip names), `selected_log: Option<PathBuf>`, `log_text: Arc<str>`, `action_error`, `action_note`, `layout: BenchLayout`.
- methods: `start/stop/restart/setup/start_tunnel/stop_tunnel`, `import_bench(path)`, `send_command(cmd)` (Calcite stdin), `backup_world()`, `refresh_backups()`, `select_log(path)`, `save_server_properties(&[(String,String)])` (includes pseudo-key `"velocity-bind"` for `velocity.toml` bind), `poll_messages()/poll_logs()/poll_process()/poll_action()`, `components() -> Vec<BenchComponent{name,hint,present}>`, `root_display()`.
- `backend::` helpers: `BenchLayout::default_root()` = `%LOCALAPPDATA%\CalciteControl\calcite-bench`; `BenchLayout::playit_secret_path()` = `%LOCALAPPDATA%\playit_gg\playit.toml`; `backend::format_bytes(u64)`; `backend::dir_size/dir_modified`; `backend::list_log_files(&layout)`; `backend::lag_summary(&str) -> (usize, Option<String>)`; `backend::ops(&layout)`, `backend::whitelist(&layout)`; `backend::list_backups(&layout)`; `backend::console_log_path(&layout)`; `backend::read_tail(path, max_bytes)`; `backend::CALCITE_URL`, `GEYSER_URL`, `FLOODGATE_URL`, `PLAYITD_URL`.
- The poll loop in `main.rs` runs every 750ms: `poll_messages()`, `poll_logs()`, `poll_process()`, `poll_action()`, then `cx.notify()` if changed. Keep `cx.notify()` off render loops.
- Bench layout on disk: `<root>/calcite/` (calcite.exe, world/, server.properties, calcite.properties, logs/latest.log, ops.json …), `<root>/velocity/` (velocity.jar, velocity.toml, forwarding.secret, plugins/), `<root>/jdk25/`, `<root>/playit/playitd.exe`, `<root>/logs/` (calcite.log, velocity.log, playit.log), `<root>/backups/`.
- Missing things: **the app currently has no CPU/RAM/storage gauges**, no log clear, the "set up" guidance only appears on the Overview, and there is no "how to set up Playit.gg" help with concrete instructions.

## What the user complained about (verbatim intent)

1. **"This has no color (I need a dark theme)"** → set `Theme::change(ThemeMode::Dark, None, cx)` after `gpui_kit::init(cx)`, and make the dark theme feel designed: accent colors used meaningfully (status badges, primary actions, active nav), not the flat light default. Consider also letting the user toggle light/dark if trivial (e.g. a small header icon), but dark must be the default.
2. **"Does not show current RAM, CPU, storage usages"** → add live system metrics: CPU %, RAM used/total, and disk used/total (for the drive of the bench folder) with progress bars/cards. Sample at a low frequency (e.g. every 1–2 s) off the UI thread, and show a small sparkline if easy. Implementation without new deps: use `std::process::Command` running `powershell`/`wmic` or read `Get-Counter`? Verify what is cheap and reliable on Windows 10/11 — e.g. `typeperf` is slow; better: read Windows perf counters via a tiny `powrprof` call would need the `windows` crate (already in lock as transitive — but adding a direct dep is not allowed), so the **recommended approach is a background thread that periodically runs a short PowerShell snippet** (e.g. `Get-Counter '\Processor(_Total)\% Processor Time'` or `(Get-CimInstance Win32_Processor).LoadPercentage`, `Get-CimInstance Win32_OperatingSystem` for RAM, `Get-PSDrive` or `Get-CimInstance Win32_LogicalDisk` for the bench drive) or uses `wmic` if present — keep the command lines Windows-only, hide the console (`hide_console`), cache the values, and degrade gracefully if the command fails (show `—`).
3. **"If some file is missing then show a button to setup or how to setup (also for playit.gg)"** → on every page where something is missing, show an actionable empty/error state: e.g. Overview and each page header — when `!layout.is_ready()` → buttons "Set up…" / "Import…" with a one-line explanation; for Playit `NeedsClaim` → show exact instructions ("Install Playit.gg, run it once and claim the agent at playit.gg/claim; the secret will be stored automatically at %LOCALAPPDATA%\playit_gg\playit.toml") + a "Start tunnel" button once ready, "Not installed" → "Run Set up…" or instructions. In Players / World / Console / Logs pages too, don't just show empty lists — show a clear "No world yet — start the server once" guide with a Start button, etc.
4. **"No log clear option"** → add "Clear log" (truncate `logs/calcite.log` and/or rotate/blank `logs/latest.log`, or a `Clear console` button) — implement in `backend.rs` (e.g. `clear_calcite_log(&layout)`) and expose in `bench.rs` + UI (Console page). It should be safe while running (truncating the app-captured log is fine; Calcite's own `latest.log` should not be truncated while the server runs — explain/prevent).
5. **"Sidebar UI does not look good"** → redesign the sidebar: proper width, breathing room, a brand header with icon/title/subtitle, sectioned nav with a clearer selected state (accent tinted background / `accent` token), hover, bottom "tunnel" status block with proper spacing, maybe small section captions ("SERVER", "HOME"). Compare `gpui-component` `sidebar` module (`Sidebar`, `SidebarGroup`, `SidebarMenuItem` — check its API in `gpui-component-1.0.0\src\sidebar\`) and consider using it; otherwise craft a clean custom nav with Buttons/`.selected()` + theme tokens. Avoid raw `w_56` guesswork — choose widths/section spacing deliberately.
6. **"Config is still minimal, does not have a lot of customizations"** → expand the Config page to a proper settings form with more `server.properties` keys and Velocity settings, grouped into sections (Server, Gameplay, World generation, Network, Proxy) and with appropriate controls: switches for booleans, inputs for numbers/strings, maybe select-style segmented buttons for difficulty/gamemode. Known `server.properties` keys (from the bench template): `motd`, `server-port`, `server-ip`, `max-players`, `difficulty` (peaceful/easy/normal/hard), `gamemode` (survival/creative/adventure/spectator), `hardcore`, `pvp`, `white-list`, `enforce-whitelist`, `online-mode`, `view-distance`, `simulation-distance`, `spawn-protection`, `allow-flight`, `allow-nether`, `enable-command-block`, `enable-status`, `enable-query`, `enable-rcon`, `max-tick-time`, `network-compression-threshold`, `pause-when-empty-seconds`, `player-idle-timeout`, `prevent-proxy-connections`, `require-resource-pack`, `resource-pack`, `resource-pack-sha1`, `level-name`, `level-seed`, `level-type`, `generate-structures`, `max-world-size`, `rate-limit`, `hide-online-players`, `broadcast-console-to-ops`, `broadcast-rcon-to-ops`, `force-gamemode`, `function-permission-level`, `op-permission-level`, `spawn-monsters` (older), `accepts-transfers`, `chat-spam-threshold-seconds`, `command-spam-threshold-seconds`, `sync-chunk-writes`, `region-file-compression`. Velocity: `bind`, `online-mode` (proxy), `player-info-forwarding-mode`, `forwarding-secret-file`, `[servers] lobby`, `try`. Implement only keys that make sense; keep `save_server_properties` generic. Add `server-port` etc. as editable too (careful: changing Calcite port requires updating velocity.toml lobby).
7. **"World page just shows backup button instead of world details"** → show real World info: level name (`level-name`), seed (`level-seed`), world size, last modified (humanised), dimension list if easy (world/dimensions dirs), players' `.dat` count, difficulty/gamemode, spawn-protection, era/advancements? Simple things that don't need NBT parsing: `world/level.dat` is NBT (could parse just the seed/levelName if you want, but don't over-engineer; `server.properties` has the seed/level-name), directory sizes of `world/region` vs `world/data`/`dimensions`, count of region files, `world/session.lock`, backups list with sizes and dates and a "Back up now" + "Restore" (restore can be a documented manual zip extract or implement by unzipping into `world/` with the server stopped — if implementing, confirm it's safe).
8. **"Player tab UI is not good"** → redesign: a clean table/list with avatar initials or icons, status dots, columns (Player, UUID short, Actions), proper spacing and hover/selected states; separate sections for Online / Operators / Whitelist / Known (maybe tabs or cards), consider adding "Add to whitelist / Op / Deop / Pardon / Ban / Kick" actions (commands: `whitelist add <name>`, `op`, `deop`, `pardon`, `ban`, `kick`) and copy-UUID action if cheap. Don't use Badge for every name; use badges only for meaningful state.
9. **"Overall UI is not good"** → apply the GPUI Kit Design Guides (`gpui-kit-design-guides` — read `C:\Users\USER\.agents\skills\gpui-kit-design-guides\references\design-guides.md`) and the design-engineering skill (`C:\Users\USER\.agents\skills\emil-design-eng\SKILL.md`). Rules: clear hierarchy (window/page title, section title, body, muted), restrained accent usage, consistent spacing scale, no nested cards, no raw colors (`cx.theme()` tokens only), state visible for hover/focus/selected/disabled/loading/error, copy style (sentence case, no "successfully", ellipsis on buttons that open dialogs), empty/loading/error states everywhere, icons + labels. Desktop convention: dense but readable, keyboard/focus intact (components give it), accessibility names for icon-only controls.

## Deliverables

1. A redesigned `src/main.rs` implementing all above; split render helpers sensibly (e.g. `render_*` methods, small reusable `stat_card`, `section`, `empty_state` helpers) — keep it readable, **don't over-engineer** (the user explicitly says "don't complicate the code").
2. Backend additions (pure `std`, unit-tested) as needed: clear-log, richer world info, system metrics sampling thread (or a `SysMetrics` struct in a new module e.g. `src/metrics.rs`), etc.
3. Dark theme as default + meaningful accent colors; check both light and dark if a toggle is added.
4. Keep `cargo check --all-targets` clean (no warnings) and `cargo test --lib` passing (add tests for new pure logic).
5. Do NOT run `cargo build`/`cargo run`. You may run `cargo check` / `cargo test` as described.
6. Update README features list.
7. Summarize changes and any API you verified from the crate sources; list anything you could not verify.

Work only inside `D:\projects\my-gpui-app`. Do not commit.
