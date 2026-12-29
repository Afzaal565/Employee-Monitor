# Employee Monitor — Windows Rust Demo MVP (0.1.0)

A visible, consent-based session monitor, SQLite ledger and HTTP webhook sender.
No GUI framework, server, browser extension, Python/Node runtime, service, scheduled
task, auto-start, or hidden background persistence. Windows x64 is the intended
production target; Linux can run synthetic demos and database/HTTP tests.

## Current verification status

This source was prepared in a writable Linux workspace without a Rust toolchain.
The SQLite migration and its constraints were exercised with the installed SQLite
engine. Rust compilation, Windows input collection, installer generation and an
external Webhook.site delivery have **not** been verified in this environment.
Run the commands below or use the included GitHub Actions workflow before deployment.
Cargo.lock must be generated on the first successful Cargo build and committed.

## Quick start: source

Install current stable Rust and the C/C++ build tools. On Windows, use the MSVC
toolchain with the Visual Studio Build Tools C++ workload (Windows SDK included).
In PowerShell, from this repository:

```powershell
rustup update stable
cargo check --all-targets
cargo test --all-targets
cargo build --release
Copy-Item config.example.toml config.toml
.\target\release\employee-monitor.exe --config config.toml demo
.\target\release\employee-monitor.exe --config config.toml status
.\target\release\employee-monitor.exe --config config.toml export demo-export.json
```

Keep the same --config path for every command. Omit --config to use config.toml
next to the executable when it exists, or the default user data directory
(%LOCALAPPDATA%\EmployeeMonitor\config.toml). The first command creates default
configuration and initializes SQLite automatically.

For Ubuntu source tests (including HTTP loopback tests), use:

```bash
cd /home/afzaal/Documents/Employee-Monitor
rustup update stable
cargo check --all-targets
cargo test --all-targets
cargo build --release
cp -n config.example.toml config.toml
./target/release/employee-monitor --config config.toml demo
./target/release/employee-monitor --config config.toml status
```

## Public webhook demonstration (synthetic only)

1. Open https://webhook.site/ yourself and copy your unique test URL.
2. Copy .env.example to .env in the same directory as config.toml.
   Edit .env to set WEBHOOK_URL to the unique HTTPS URL and optionally
   SYNC_INTERVAL_SECONDS=5 for quick testing. Keep sync_real_activity = false
   in config.toml. The URL is private: never commit .env.
   The CLI reads process environment variables first, then .env, then TOML.
   Changing .env requires restarting a running session, not recompiling.
   For the portable EXE, placing .env next to the executable selects that folder
   as the config directory even before config.toml exists. For an installed EXE,
   place .env in %LOCALAPPDATA%\EmployeeMonitor beside config.toml.
3. Queue an artificial record and send it:

```powershell
.\target\release\employee-monitor.exe --config config.toml demo
.\target\release\employee-monitor.exe --config config.toml sync
.\target\release\employee-monitor.exe --config config.toml status
```

The posted JSON has this shape (actual IDs and timestamp are generated):

```json
{
  "event_id": "generated-uuid",
  "device_id": "generated-device-id",
  "session_id": "generated-session-id",
  "event_type": "activity_summary",
  "timestamp": "2026-12-29T12:00:00.000Z",
  "data": {
    "active_seconds": 300,
    "idle_seconds": 60,
    "keyboard_activity_count": 120,
    "mouse_activity_count": 85
  }
}
```

No app names, titles, device serial numbers, hostnames, usernames, raw input,
clipboard contents or employee names are transmitted. Synthetic and real device
IDs are separate randomly generated UUIDs. A stable event UUID is also used as
the Idempotency-Key HTTP header. Failed sends retain data and retry after
5, 10, 20, 40 seconds, etc., capped at one hour. A successful 2xx response changes
queue state to success; neither successful nor failed attempts delete local rows.
HTTP redirects are rejected and the URL/token is not logged.

The default blank endpoint supports offline operation. A synthetic record is
queued even with no endpoint. Change the URL in TOML and run sync; restart a running
session to reload configuration. Sync manually processes up to 100 due events per
invocation, stopping after the first failure; the automatic worker sends up to
20 due events per configured interval, checking for stop between requests. It is
intentionally bounded to keep HTTP operations independent of collection. Run
manual sync to drain larger backlogs.
Records can be delivered again if a crash occurs after the receiver accepts them
but before the local acknowledgement commits. The receiver must enforce uniqueness
using event_id/Idempotency-Key for true end-to-end deduplication. Webhook.site is
an inspector, not an idempotent production consumer.

## Real Windows work sessions

Only use with informed authorization from the employee and organization. Do not
enable monitoring on private/non-work applications, authentication interfaces,
or personal sessions. Consent is requested at each start; the terminal is the
visible status interface. The application never starts automatically.

Set allowed_work_applications to a small list of approved non-sensitive executable
basenames such as ["notepad.exe"] for testing; leave browser, password manager,
communications and authentication software unapproved. An empty list disables
input-specific and per-app tracking. application_tracking_enabled = false also
disables those collectors. Active/idle time remains session-wide.

```powershell
.\target\release\employee-monitor.exe --config config.toml start
```

Type START in the interactive terminal. In a second terminal use the same config:

```powershell
.\target\release\employee-monitor.exe --config config.toml status
.\target\release\employee-monitor.exe --config config.toml pause
.\target\release\employee-monitor.exe --config config.toml status
.\target\release\employee-monitor.exe --config config.toml resume
.\target\release\employee-monitor.exe --config config.toml stop
```

Ctrl+C in the monitoring console also stops collection and flushes the partial
summary. Abrupt termination can lose the current unflushed interval; already
committed rows survive. A stale session is marked interrupted on next start
or status. No monitoring continues when the console process exits. For a visibly
running synthetic session on Linux or Windows, use start --demo.

Privacy scope and sampling details:

- Windows GetLastInputInfo estimates idle time. No raw keyboard or mouse content
  is needed for the idle calculation.
- Approved foreground executable identification uses only the basename of the
  process image; full paths are not stored and window titles are never queried.
- Windows desktop input callbacks count key-down categories and mouse button/wheel
  categories only while an approved foreground window is selected. They do not
  dereference the input-data pointer, retrieve key codes, capture typed content,
  record clicks' location, or store mouse movement. Counts include repeated key
  presses reported by Windows. Movement alone updates idle detection, not count.
- Collection is sampled at approximately one second; app duration is estimated
  active foreground seconds, not CPU time. Brief app switches between samples can
  be missed. Idle rows summarize the idle seconds within each saved interval,
  not exact continuous idle-spell boundaries. A long sleep/stall is skipped.
- Pausing stops collection; resuming is explicit. Sync of existing queued data may
  continue even while paused. A queued real-data record is not deleted by pause.
- Real records remain local unless sync_real_activity is explicitly enabled. Only
  enable for an authorized private HTTPS receiver with proper access controls.
  Webhook.site is specifically blocked for real-data delivery even if enabled;
  NEVER configure another public inspector with real sync enabled. Real and synthetic
  events use separate device IDs. Application usage is always local and not synced.
- Local SQLite and JSON exports are not encrypted by the application. Use Windows
  account permissions and disk encryption and define a retention/deletion policy
  before any real deployment. This is a demo, not an enterprise monitoring product.

## Database and export

Seven tables: monitoring_sessions, activity_summaries, application_usage,
idle_periods, sync_queue, sync_logs, settings. The database uses SQLite WAL,
foreign keys, FULL synchronous write mode and transactional schema migrations
via PRAGMA user_version. Summaries, app/idle rows and queue insertion commit in
one transaction. Queue acknowledgement and attempt logs commit in one transaction.
UUIDs are used for event/session/usage/idle/log IDs; settings uses its logical key.
The application locks the session and sync worker independently to avoid concurrent
collection or duplicate simultaneous sends for the same database.

Inspect using status and export [new-file.json], or open the database with a
SQLite reader (read-only). Exports contain local records, including application
usage; store them privately. Existing export files are never overwritten.
If an administrator has authorized deletion, stop the monitor and sync commands
before removing the user data directory and associated exports. Do not delete
a live SQLite WAL file.

## Portable and standard Windows installer

After passing tests, generate release binaries on a Windows x64 machine:

```powershell
cargo build --release
New-Item -ItemType Directory -Force dist, portable | Out-Null
Copy-Item target/release/employee-monitor.exe portable/
Copy-Item config.example.toml portable/config.toml
Copy-Item .env.example portable/.env.example
Copy-Item README.md portable/
Compress-Archive -Path portable/* -DestinationPath dist/Employee-Monitor-Portable-x64.zip -Force
```

Extract to a writable folder. Keep the included config.toml alongside the EXE.
Run .\employee-monitor.exe demo or .\employee-monitor.exe start --demo in PowerShell.
Stop monitoring before deleting the portable directory.

To build a standard per-user installer, install Inno Setup 6 on Windows and run:

```powershell
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" installer/employee-monitor.iss
```

The installer writes dist/Employee-Monitor-Setup-x64.exe. It installs to the
current user's LocalAppData\Programs\EmployeeMonitor, creates configuration
only if missing, and adds visible Start Menu shortcuts. No startup registry
entries, services, or scheduled tasks are created. Windows Settings > Apps >
Installed apps > Employee Monitor Demo > Uninstall (or Start Menu Uninstall)
removes the program. Stop the monitor first. The installer preserves the
database/config/logs for inspection; remove %LOCALAPPDATA%\EmployeeMonitor
manually only when authorized.

The included .github/workflows/windows-build.yml runs Linux and Windows tests,
builds the Windows release, smoke-tests demo/status/export, and uploads the
portable ZIP, standalone EXE and installer as separately named Actions artifacts.
Push this repository (or manually select Run workflow on the Actions tab).
Open the run for Build Employee Monitor Windows EXE, then download
Employee-Monitor-EXE-x64 for the standalone binary,
Employee-Monitor-Portable-x64 for the portable package, or
Employee-Monitor-Setup-x64 for the installer. The EXE is uploaded before the installer
step so a packaging failure does not prevent downloading a successfully built EXE.
The CI intentionally uses no actual webhook URL or real activity.
The executable and installer are unsigned demo builds; Windows may warn.
No installer or executable has been fabricated or bundled in this source ZIP.

## Test checklist

| Test | How to verify |
| --- | --- |
| Schema initialization/version migration | cargo test --all-targets |
| Atomic summary and queue persistence | database/rollback integration tests |
| Stable UUID local deduplication | integration test inserts same event twice |
| State transitions | integration test plus interactive start/pause/resume/stop |
| HTTP JSON and idempotency header | loopback HTTP test asserts exact JSON and header |
| 2xx acknowledgement | loopback 204/200 test |
| 503 and network failure retention | loopback 503 and disconnected endpoint tests |
| Recovery after retry delay | test forces due timestamp; manually wait for natural retry |
| Public webhook safety | test guards real queue selection and Webhook.site |
| Windows idle/app/input counting | manual on Windows; approve only notepad.exe |
| Installer/uninstaller | run generated setup on a Windows test machine |

Manual Windows validation: set collection_interval_seconds = 5 and
idle_threshold_seconds = 10, approve notepad.exe, run start, type harmless dummy
text in Notepad, click a mouse button, then wait idle. In a second terminal
pause/status/resume/stop. Export and check that approved application and counts
are present, active plus idle seconds approximately match running time, and
no application or input activity was collected during pause. Repeat in a
non-approved app and verify no app/input-specific rows for it. Test stopping
and restarting the console; then test the synthetic webhook demo separately.
