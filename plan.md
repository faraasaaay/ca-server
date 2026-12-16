# Calcite Server (GPUI Kit) — Full Redesign & Improvement Plan

This plan covers the complete architecture, backend, and UI redesign of **`calcite-server`** (`D:\projects\my-gpui-app`, Rust edition 2024, `gpui-kit = "1"`, Windows target). It is structured for clean, incremental execution with zero new crate dependencies, zero local `cargo build`/`cargo run` invocations, and full compliance with the local GPUI Kit 1.0.0 APIs and design guides.

---

## 1. Hard Constraints & Guardrails

| Constraint | Rule |
| :--- | :--- |
| **Workspace scope** | Work exclusively inside `D:\projects\my-gpui-app`. Do not commit. |
| **Package & CI** | Keep package/binary name `calcite-server`. Do not modify `Cargo.toml` package name or `.github/workflows/windows.yml` artifact/job names. |
| **Dependencies** | **Zero new crates.** Only `gpui-kit = "1"` in `Cargo.toml`. Do not promote transitive lockfile crates (`sysinfo`, `windows`) to direct dependencies. All new backend/metrics code must use `std` only. |
| **Build commands** | **Never run `cargo build` or `cargo run`.** Verify exclusively with `$env:CARGO_TARGET_DIR = "D:\projects\my-gpui-app\target"; cargo check --all-targets` (must be warning-free) and `cargo test --lib` (keep all 17 existing tests green + add tests for new pure logic). |
| **Windows GUI safety** | Keep `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in `src/main.rs` and apply `backend::hide_console` (`CREATE_NO_WINDOW`) to every spawned child process, including the new metrics sampler and backup restore commands. |
| **No guessed APIs** | Verify every GPUI Kit widget, theme token, and icon against the local unpacked crate sources under `D:\rust\cargo\registry\src\index.crates.io-1949cf8c6b5b557f\` before writing code. |
| **Code simplicity** | Keep the codebase readable and flat; split `src/main.rs` into clean `render_*` methods and small reusable UI helpers rather than introducing heavy abstractions or extra layers. |

---

## 2. Phase 0 — Pre-Flight Source & Design Guide Audit

Before editing any Rust file, read and record exact signatures from these local sources:

1. **Design guides**:
   - `C:\Users\USER\.agents\skills\gpui-kit-design-guides\references\design-guides.md`
   - `C:\Users\USER\.agents\skills\emil-design-eng\SKILL.md`
2. **Theme tokens**:
   - `gpui-component-1.0.0\src\theme\theme_color.rs` — verify exact `ThemeColor` fields (`background`, `foreground`, `muted`, `muted_foreground`, `border`, `primary`, `primary_foreground`, `sidebar`, `sidebar_foreground`, `accent`, `accent_foreground`, `secondary`, `group_box`, `danger`, `success`, `warning`, `info`, `ring`, `radius`). Never hard-code hex/rgb values.
3. **Component APIs**:
   - `gpui-component-1.0.0\src\sidebar\` — inspect `Sidebar`, `SidebarGroup`, `SidebarMenuItem` to decide whether to use them directly or build a leaner custom sidebar with `Button::selected()`.
   - `gpui-component-1.0.0\src\progress\` — verify `Progress::new(id).value(f32).color(hsla)` and `ProgressCircle`.
   - `gpui-component-1.0.0\src\chart\` — inspect `LineChart` / `AreaChart` to see if a compact CPU/RAM sparkline fits cleanly without boilerplate; skip if overly verbose. **Verified note**: `LineChart::new(data)` is an `IntoPlot` with axes/grid/animation/interactivity (`line_chart.rs`); for a tiny sparkline the leaner option is a row of thin `div` bars from the history samples (no chart dependency surface).
   - `gpui-component-1.0.0\src\tab\` — confirm `TabBar::new(id).segmented().selected_index(n)` for Players sub-views and Config enum selectors (`difficulty`, `gamemode`).
4. **Icon bundle**:
   - `gpui-kit-assets-1.0.0\default-icons.txt` — confirm every `IconName` used. Stick strictly to verified icons (`Globe`, `LayoutDashboard`, `SquareTerminal`, `CircleUser`, `Settings`, `Settings2`, `FileText`, `File`, `Folder`, `FolderOpen`, `HardDrive`, `Play`, `Square`, `RotateCw`, `RefreshCw`, `LoaderCircle`, `CircleCheck`, `CircleAlert`, `CircleX`, `Plus`, `User`, `Network`, `Copy`, `Calendar`, `Map`, `Star`, `Eye`, plus sun/moon icons only if confirmed in `default-icons.txt`). Never use `Activity`, `Power`, `Shield`, `Save`, `Trash`, `Clock`, or `Zap`.

---

## 3. Phase 1 — Pure `std` Backend & System Metrics

### 3.1 Live System Metrics Module (`src/metrics.rs`)

Create `src/metrics.rs` and re-export `pub mod metrics;` in `src/lib.rs`.

- **Data model**:
  - `SysMetrics`: `cpu_pct: Option<f32>`, `ram_used_bytes: Option<u64>`, `ram_total_bytes: Option<u64>`, `disk_used_bytes: Option<u64>`, `disk_total_bytes: Option<u64>`, `disk_drive: String`, `sampled_at: Option<Instant>`.
  - Helper methods: `ram_pct() -> Option<f32>`, `disk_pct() -> Option<f32>`.
  - `MetricsHistory`: fixed-capacity ring buffer (e.g., `VecDeque<f32>`, max 30 samples) for CPU % and RAM %.
- **Windows sampling strategy (zero new crates)**:
  - Spawn a single low-priority background `std::thread` inside `MetricsSampler::start(bench_root: PathBuf)` that polls every **2 seconds** (stops cleanly via `Arc<AtomicBool>` on drop).
  - Extract the drive letter from `bench_root` (defaulting to `C` if unavailable).
  - Run **one batched PowerShell command** per tick (hidden via `backend::hide_console`, flags `-NoProfile -NonInteractive -Command`) that prints a single pipe-delimited line `cpu|ram_used|ram_total|disk_used|disk_total`:
    - CPU: `(Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average`
    - RAM: `Win32_OperatingSystem` (`TotalVisibleMemorySize` and `FreePhysicalMemory`, converted from KB to bytes)
    - Disk: `Win32_LogicalDisk -Filter "DeviceID='D:'"` (`Size` and `FreeSpace`)
  - **Performance tip**: If spawning PowerShell every 2s causes noticeable CPU overhead, keep a single persistent child `powershell.exe -NoProfile -NonInteractive -Command -` loop with `Start-Sleep -Seconds 2` emitting one line per tick to stdout, read line-by-line on the background thread. This avoids process-spawn overhead on every sample while remaining 100% pure `std` and hidden via `CREATE_NO_WINDOW`.
  - **Graceful degradation**: Any parse or process failure leaves fields as `None`, which the UI renders as `—` without crashing or spamming logs.
- **Unit tests (pure Rust, platform-independent)**:
  - `parse_metrics_line` with valid values, missing/empty fields, non-numeric garbage, and zero-division edge cases.
  - `extract_drive_letter` with `D:\projects\...`, `\\?\C:\...`, and relative paths.
  - `MetricsHistory` cap/eviction behavior.
- **Implementation note (verified APIs)**: `ClipboardItem` is `gpui::ClipboardItem` with `ClipboardItem::new_string(String)` / `From<String>`; call `cx.write_to_clipboard(ClipboardItem::from(text))` (or `.new_string(text)`). `IconName::Sun` and `IconName::Moon` **do exist** in `default-icons.txt`; `lock` / `wrench` do **not** exist — pick from the verified list only.
  - `AlertDialog` is opened with `window.open_alert_dialog(cx, |alert, _, _| alert.title(..).description(..).show_cancel(true).ok_text(..).ok_variant(ButtonVariant::Danger).on_ok(|_, window, cx| { ...; true }))` — **`on_ok` returns `bool`** (true closes the dialog); there is no `on_confirm`.
  - `Theme::change(mode, Some(window), cx)` is fine; the `Window` param is accepted for compatibility and unused, so `None` works too.
  - `Selectable` (for `Button::selected`) is re-exported from `gpui_kit::component` (`use gpui_kit::component::Selectable as _;`).

### 3.2 Log Clearing (`src/backend.rs`)

Add `clear_calcite_log(layout: &BenchLayout, server_running: bool) -> Result<String, String>`:

- Always truncate `<root>/logs/calcite.log` (the app-captured stdout/stderr log) safely using `OpenOptions::new().write(true).truncate(true)`.
- If `!server_running`, also safely clear or truncate `<root>/calcite/logs/latest.log` if present, returning `"Cleared console and latest server log."`.
- If `server_running`, **do not** truncate `calcite/logs/latest.log` (Calcite holds an open file handle on Windows); truncate only `logs/calcite.log` and return `"Cleared console buffer (Calcite's latest.log is active while running)."` so the user understands why.
- Add unit tests in `src/backend.rs` using a temp directory verifying both `server_running = false` and `server_running = true` behavior.

### 3.3 Richer World & Backup Inspection (`src/backend.rs`)

Add structured, zero-NBT-dependency world and backup inspection:

- `WorldDetails` struct:
  - `exists: bool`
  - `level_name: String` (from `server.properties` `level-name`, default `"world"`)
  - `seed: Option<String>` (from `server.properties` `level-seed`)
  - `total_bytes: u64`
  - `last_modified: Option<SystemTime>`
  - `region_bytes: u64`, `region_file_count: usize` (`world/region/*.mca`)
  - `data_bytes: u64` (`world/data`)
  - `dimensions: Vec<DimensionInfo>` (`name`, `bytes`, scanning `world/dimensions/*`, `world/DIM-1`, `world/DIM1` if present)
  - `playerdata_count: usize` (`world/playerdata/*.dat`)
  - `session_locked: bool` (`world/session.lock` exists)
- `BackupEntry` struct:
  - `name: String`, `path: PathBuf`, `bytes: u64`, `modified: Option<SystemTime>`
  - `list_backup_entries(layout: &BenchLayout) -> Vec<BackupEntry>` sorted newest-first.
- Safe World Restore:
  - `restore_backup(layout: &BenchLayout, backup_name: &str, server_running: bool) -> Result<String, String>`:
    - Reject immediately if `server_running` (`"Stop the server before restoring a backup."`).
    - Validate `backup_name` (must end in `.zip`, no path separators or `..`, must resolve inside `<root>/backups/`).
    - Move current `world/` to a temporary safety folder (`world.pre-restore`), extract the zip via hidden PowerShell `Expand-Archive`, and remove the temp folder on success (or roll back on failure).
- Add pure `std` helpers `format_relative_time(SystemTime) -> String` (e.g., `"2m ago"`, `"3h ago"`, `"4d ago"`) and unit tests for `inspect_world`, `list_backup_entries`, path-traversal validation in `restore_backup`, and `format_relative_time`.

### 3.4 Extended Config & Velocity Persistence (`src/backend.rs`)

- Verify `save_server_properties` preserves all existing keys/comments in `server.properties` and only updates modified keys cleanly.
- Extend Velocity config saving (`velocity.toml`) beyond `velocity-bind` to support:
  - `velocity-bind` (`bind`)
  - `velocity-online-mode` (`online-mode`)
  - `velocity-forwarding-mode` (`player-info-forwarding-mode`)
  - `velocity-forwarding-secret-file` (`forwarding-secret-file`)
  - `velocity-lobby` (`[servers] lobby`)
  - `velocity-try` (`try`)
- **Port sync safeguard**: If the user edits `server-port` in `server.properties` and `[servers] lobby` currently points to `127.0.0.1:<old_port>`, either auto-update the lobby port alongside it (with a clear note) or highlight a mismatch warning on the Config page so Velocity never breaks silently.
- Add unit tests for Velocity TOML key updates and port-sync detection.

---

## 4. Phase 2 — State & Worker Integration (`src/bench.rs`)

Keep `BenchState` lean and responsive without blocking the UI thread:

1. **Metrics integration**:
   - Store `metrics_sampler: MetricsSampler`, `sys_metrics: SysMetrics`, `cpu_history: Vec<f32>`, `ram_history: Vec<f32>`.
   - Add `poll_metrics(&mut self) -> bool` called inside the existing 750ms timer loop in `src/main.rs` (only returns `true` when a newer sample arrived, avoiding unnecessary `cx.notify()` calls).
2. **Console clear**:
   - Add `clear_console(&mut self)` calling `backend::clear_calcite_log(&self.layout, self.phase.is_running())`, resetting `self.console = Arc::from("")`, and setting `self.action_note` or `self.action_error`.
3. **World & backup refresh**:
   - Store `world_details: WorldDetails` and `backup_entries: Vec<BackupEntry>`, refreshed on startup, after server stop, and after backup/restore actions.
   - Add `restore_backup(&mut self, name: String)` running on the existing background action worker so the UI stays responsive.
4. **Player management commands**:
   - Add `run_player_command(&mut self, action: PlayerAction, player: &str)` (`Kick`, `Ban`, `Pardon`, `Op`, `Deop`, `WhitelistAdd`, `WhitelistRemove`).
   - Validate player names (non-empty, no newlines/control characters) before calling `send_command(...)`, and refresh `ops` / `whitelist` shortly after.

---

## 5. Phase 3 — UI Foundation, Theme & Navigation (`src/main.rs`)

### 5.1 Dark Theme Default + Light/Dark Toggle

- Immediately after `gpui_kit::init(cx)` in `main()`:
  ```rust
  use gpui_kit::component::theme::{Theme, ThemeMode};
  Theme::change(ThemeMode::Dark, None, cx);
  ```
- Store `dark_mode: bool` (initialized `true`) on `CalciteApp`.
- Add a compact theme toggle button in the sidebar footer (or top header) that flips `dark_mode` and calls `Theme::change(mode, Some(window), cx)` (verify exact `Theme::change` signature in `gpui-component-1.0.0`).
- **Strict token discipline**: Replace any remaining hard-coded colors with `cx.theme()` semantic tokens:
  - Page canvas: `cx.theme().background`
  - Sidebar surface: `cx.theme().sidebar` with `cx.theme().border` right divider
  - Cards / grouped panels: `cx.theme().group_box` (or `secondary`) with `border_1().border_color(cx.theme().border)` — **never nest cards inside cards**
  - Semantic accents: `success` (Running / Online), `warning` (Starting / Stopping / NeedsClaim), `danger` (Failed / Stop / Ban), `info` (Setup / Tips), `primary` (Primary CTA), `muted_foreground` (captions & secondary labels).

### 5.2 Reusable UI Helpers (Anti-Bloat Pattern)

Keep `src/main.rs` clean by defining small, pure helper functions:

- `page_header(title, subtitle, right_slot, cx)` — consistent typography (`text_2xl font_semibold` + `text_sm text_color(muted_foreground)`), unified spacing.
- `panel(cx)` — single-level surface (`rounded_lg border_1 border_color(border) bg(group_box) p_4`).
- `stat_card(id, label, value, detail, progress_pct, bar_color, cx)` — uniform height/padding metric card with `Progress::new(id).value(pct).color(bar_color)`.
- `empty_state(icon, title, message, actions, cx)` — centered, actionable state used consistently across every page when files, world, players, or logs are missing.
- `missing_bench_banner(this, window, cx)` — compact top-of-page alert bar shown whenever `!layout.is_ready()` with **Set up…** and **Import…** buttons and a concise count of missing components.
- **Copy standards**: Sentence case everywhere, no `"successfully"`, ellipsis (`…`) on buttons that open dialogs (`Set up…`, `Import…`, `Restore…`, `Playit guide…`), tooltips/accessible labels on icon-only controls.

### 5.3 Redesigned Sidebar

Evaluate `gpui_kit::component::sidebar` first; if its API is clean, use `Sidebar` + `SidebarGroup` + `SidebarMenuItem`. Otherwise, build a crisp custom sidebar with deliberate layout:

- **Fixed width**: `w_60` (240px) with `p_3`, `gap_4`, `bg(cx.theme().sidebar)`, `border_r_1().border_color(cx.theme().border)`.
- **Brand header**: Server icon in an accent-tinted pill + `"Calcite Server"` (`font_semibold`) + `"Calcite 26.3 · Velocity"` (`text_xs text_color(muted_foreground)`).
- **Sectioned navigation**:
  - `SERVER` (uppercase `text_xs` muted caption): **Overview** (`LayoutDashboard`), **Console** (`SquareTerminal`), **Players** (`CircleUser`), **World** (`Globe`).
  - `SYSTEM`: **Config** (`Settings`), **Logs** (`FileText`).
  - Active item uses `.selected(true)` + accent-tinted fill/left indicator; inactive items use `.ghost()` with clear hover states. Show subtle count pills where helpful (e.g., online player count on Players).
- **Bottom Tunnel & Utility Footer**:
  - Compact Playit.gg status block with status dot (`success` / `warning` / `danger` / `muted_foreground`), phase label, and a single contextual button:
    - `Running` → **Stop**
    - `Stopped` → **Start**
    - `NeedsClaim` / `NotInstalled` → **Setup guide…** (opens Playit.gg setup dialog)
  - Subtle Light/Dark theme toggle button alongside the bench folder path or version label.

### 5.4 Playit.gg Setup Guide Dialog

Create a dedicated `open_playit_guide_dialog(window, cx)` using `window.open_dialog(...)`:

1. Explains the current Playit state (`NotInstalled` vs `NeedsClaim` vs `Stopped`).
2. Step-by-step instructions:
   - Step 1: Run **Set up…** (if `playitd.exe` is missing) or install Playit.gg.
   - Step 2: Run Playit once and claim the agent at `playit.gg/claim`.
   - Step 3: Confirm the secret file exists at `%LOCALAPPDATA%\playit_gg\playit.toml` (show live detected/missing status badge).
   - Step 4: Click **Start tunnel** in Calcite Server.
3. Footer buttons: **Run Set up…** (when `NotInstalled`), **Start tunnel** (when secret is present), and **Close**.

---

## 6. Phase 4 — Page-by-Page Redesign

### 6.1 Overview Page

- **Top control bar**: Server status badge (`Phase::label()`), uptime counter (when running), lag warning pill (from `backend::lag_summary`), and primary lifecycle buttons (**Start** primary, **Restart** outline, **Stop** danger — properly disabled during busy/stopped states).
- **Missing setup banner**: Shown automatically if `!layout.is_ready()` with **Set up…** and **Import…**.
- **Live Resource Usage row (3 equal columns)**:
  - **CPU**: Current `%` + `Progress` bar (colored `primary`, switching to `warning` ≥ 75% and `danger` ≥ 90%) + optional compact sparkline if `LineChart` is lightweight.
  - **Memory**: `used / total` (formatted via `backend::format_bytes`) + `%` + `Progress` bar.
  - **Storage**: Bench drive letter + `used / total` + `%` + `Progress` bar + subtitle showing current world size.
  - Displays `—` cleanly if a metric is unavailable.
- **System Status & Tunnel row (2 columns)**:
  - **Bench Components**: Clean checklist of `bench.components()` with `CircleCheck` (`success`) or `CircleAlert` (`warning`) and a **Set up…** button if any component is missing.
  - **Playit.gg Tunnel**: Current tunnel phase, actionable guidance for `NeedsClaim` / `NotInstalled`, **Playit guide…** button, and **Start/Stop tunnel** button.

### 6.2 Console Page

- **Header toolbar**: Server status indicator, lag summary if warnings exist, **Clear log** button (calls `bench.clear_console()`, shows brief inline feedback note), and **Scroll to bottom** button.
- **Log stream viewport**:
  - Full-height panel using `.overflow_y_scroll()` + `.track_scroll(&console_scroll)` (preserving auto-scroll to bottom on new output).
  - Monospace styling with readable line height.
  - Empty state when no output exists: icon + `"No console output yet"` + `"Start the server to stream live Calcite logs."` + **Start server** button (or **Set up…** if bench is missing).
- **Command input bar**:
  - `Input` (`w_full()`, placeholder `"Enter server command (e.g. list, say hello)…"`) + **Send** primary button.
  - Disabled with clear muted hint when server is not running.

### 6.3 Players Page

- **Top bar**: Segmented `TabBar` switching between **Online (N)**, **Operators (N)**, **Whitelist (N)**, and **Known (N)**, plus an inline quick-action bar (`Input` for player name + **Whitelist** / **Op** buttons when running).
- **Structured Player Table**:
  - Clean header row (`Player`, `UUID`, `Status`, `Actions`) and comfortable row padding with hover highlight.
  - Each row renders:
    - Avatar circle with player initial (or `CircleUser` icon) + small status dot (`success` if online, `muted_foreground` if offline).
    - Player name (`font_medium`).
    - Truncated UUID (first 8 chars + `…`) with a compact **Copy** icon button (`IconName::Copy`) copying the full UUID to clipboard (`cx.write_to_clipboard`).
    - Meaningful state badge only where relevant (e.g., `OP` in `warning`/`accent` tone; never wrap every name in a badge).
    - Contextual action buttons (enabled when server is running):
      - Online tab: **Kick…**, **Ban…**, **Op / Deop**
      - Operators tab: **Deop**
      - Whitelist tab: **Remove**
      - Known tab: **Whitelist**, **Op**, **Pardon**
    - Destructive actions (**Kick…**, **Ban…**) open `window.open_alert_dialog` before dispatching the command.
- **Empty states**: Dedicated guidance per tab (e.g., `"No players online"` when running vs. `"Server is stopped — start the server to manage live players"` with **Start server** button).

### 6.4 World Page

- **Missing world empty state**: If `!world_details.exists`, render `empty_state` explaining `"No world folder yet — start the server once to generate the world."` with **Start server** (or **Set up…** if bench is not ready).
- **World Overview Grid** (2 panels side-by-side):
  - **World Details**: Level name, seed (with **Copy** button), total size, last modified (humanized), difficulty & gamemode (from `server.properties`), spawn protection radius, and `session.lock` status (`Active` badge if locked).
  - **Storage Breakdown**: Region files (`world/region` size + `.mca` file count), `world/data` size, player `.dat` count, and a clean list of detected dimensions with sizes.
- **Backups Panel**:
  - Header with backup count and **Back up now** button (disabled with spinner/busy state while backing up).
  - Table/list of `backup_entries` showing filename, formatted size, modified date/relative time, and **Restore…** button (disabled while server is running with inline note `"Stop server to restore"`, guarded by `window.open_alert_dialog` warning that current world files will be replaced).
  - Empty state when no backups exist yet (`"No backups yet — create your first snapshot before making major changes."`).

### 6.5 Config Page

- **Top sticky action bar**: Title + unsaved-changes indicator (`"Unsaved changes"` badge when dirty) + **Reset** and **Save changes** buttons. When the server is running, display an info note: `"Restart the server to apply saved changes."`
- **Missing config empty state**: If `server.properties` is missing, show `empty_state` with **Set up…** or **Start server** (to generate defaults).
- **Grouped Settings Form** (clean 2-column label/control layout inside single-level section panels):
  1. **Server**: `motd` (Input), `server-port` (Input + Velocity port-sync notice), `server-ip` (Input), `max-players` (Input), `player-idle-timeout` (Input), `pause-when-empty-seconds` (Input), `enable-status` (Switch), `hide-online-players` (Switch).
  2. **Gameplay**: `difficulty` (segmented `TabBar`: Peaceful / Easy / Normal / Hard), `gamemode` (segmented `TabBar`: Survival / Creative / Adventure / Spectator), `hardcore` (Switch), `pvp` (Switch), `force-gamemode` (Switch), `allow-flight` (Switch), `spawn-protection` (Input), `op-permission-level` (Input), `function-permission-level` (Input).
  3. **World Generation**: `level-name` (Input), `level-seed` (Input), `level-type` (Input), `max-world-size` (Input), `view-distance` (Input), `simulation-distance` (Input), `generate-structures` (Switch), `allow-nether` (Switch).
  4. **Security & Network**: `online-mode` (Switch), `white-list` (Switch), `enforce-whitelist` (Switch), `prevent-proxy-connections` (Switch), `enable-command-block` (Switch), `broadcast-console-to-ops` (Switch), `sync-chunk-writes` (Switch), `accepts-transfers` (Switch), `network-compression-threshold` (Input), `rate-limit` (Input), `max-tick-time` (Input), `region-file-compression` (Input).
  5. **Resource Pack & Query/RCON**: `require-resource-pack` (Switch), `resource-pack` (Input), `resource-pack-sha1` (Input), `enable-query` (Switch), `enable-rcon` (Switch), `broadcast-rcon-to-ops` (Switch).
  6. **Velocity Proxy**: `bind` (Input), proxy `online-mode` (Switch), `player-info-forwarding-mode` (Input), `forwarding-secret-file` (Input), `[servers] lobby` (Input), `try` (Input).
- Only initialize `InputState` entities once (on load/reset) rather than recreating them in `render()`.
- **Verified picker API**: `TabBar::new(id).segmented().selected_index(n).children(Tab::new().label(..))` with `TabBar::on_click(|ix: &usize, window, cx| ...)`; map the clicked index to the enum value and store it on the view. Restart-to-apply note is correct: `server.properties` is read by Calcite at boot.

### 6.6 Logs Page

- **Split layout**:
  - Left column (`w_64`): List of log files from `backend::list_log_files(&layout)` with `FileText` icons, filenames, and selected state.
  - Right column (`flex_1`): Selected log header with filename, **Refresh** button, **Clear log** button (enabled when `calcite.log` is selected), and scrollable monospace viewer.
- **Empty states**: Clear guidance if no log files exist yet (with **Start server** or **Set up…** action).

---

## 7. Phase 5 — Verification, Docs & Final Handoff

1. **Compile & warning check** (no `cargo build` / `cargo run`):
   ```powershell
   $env:CARGO_TARGET_DIR = "D:\projects\my-gpui-app\target"
   cargo check --all-targets
   ```
   Fix all compiler warnings (dead code, unused imports, shadowed variables).
2. **Unit tests**:
   ```powershell
   $env:CARGO_TARGET_DIR = "D:\projects\my-gpui-app\target"
   cargo test --lib
   ```
   Verify all 17 existing tests pass alongside new tests for:
   - `metrics`: line parsing, drive-letter extraction, history ring buffer.
   - `backend`: `clear_calcite_log` (running vs. stopped), `inspect_world`, `list_backup_entries`, `restore_backup` path validation, `format_relative_time`, Velocity config updates.
3. **Update `README.md`**:
   - Document dark/light theme support, live CPU/RAM/storage monitoring, expanded `server.properties` & Velocity configuration, World details & backup restore, redesigned Players management, Console log clearing, and guided Setup / Playit.gg instructions.
4. **Final summary**:
   - List modified/added files, new unit tests, every GPUI Kit API verified directly against the local vendored crate sources, and any visual/runtime behavior that could not be verified without running the GUI binary.
