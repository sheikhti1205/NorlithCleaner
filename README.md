# Norlith Cleaner

A local Windows 11 memory-maintenance and system-monitor utility: it runs the memory
operations you choose, shows live CPU, memory, GPU, NPU, storage, battery and network
readings, records a local usage history, and provides a customizable edge rail. Nothing is
uploaded and no account is needed.

Norlith Cleaner is an independent community successor to
[Windows Memory Cleaner](https://github.com/IgorMundstein/WinMemoryCleaner) by Igor
Mundstein. It is not affiliated with or endorsed by the original author.

## Status

No stable release yet. The latest pre-release, `v1.0.0-beta.3`, is on the
[releases page](https://github.com/sheikhti1205/NorlithCleaner/releases), unsigned and with the
warning that brings explained below; `v1.0.0-beta.1` and `v1.0.0-beta.2` are kept for the record
and are superseded. Those published pre-releases are builds of the earlier .NET version; the
Rust version ships with the next release.

The program builds, all eight memory operations are run on every build
with what each one returned, the tests pass in GitHub Actions, and every build starts the
published executable on the runner: it proves the window appears and answers, puts the
notification-area icon in the runner's tray and checks that it comes back after the message
Explorer sends when it restarts, closes the window, and saves a picture of each page and one of
the open rail window. What
that does not cover is Windows 11 itself: the runner is Windows Server, so a real desktop,
signing out and back in, sleep and resume, and hours of use are still unproven until a
release candidate goes through
[`docs/RELEASE-CHECKLIST.md`](docs/RELEASE-CHECKLIST.md). Treat the repository as pre-release
until a stable release exists here.

## What it does

- Shows installed, in-use and available physical memory, plus virtual-memory commit.
- Runs a selectable set of Windows memory-maintenance operations, one run at a time.
- Reports what each operation actually did, including the code the call returned when one
  fails.
- Sits in the notification area if you want it to, and can start with Windows.
- Shows dedicated Overview, CPU, Memory, GPU, NPU, Storage, Battery, Network, Usage history,
  Cleanup, Schedule, Activity, Settings and About pages, with honest unavailable states.
- Switches the app's vector icon style between the bundled Lucide (default), Tabler and
  original Classic sets, and keeps chart range and presentation per page, remembered Live
  duration, and the shared chart height across navigation and restarts; timeline charts follow the newest
  reading, freeze into absolute-time inspection on pan, and offer Resume to follow again.
  Clicking a painted timeline bar drills into that bucket's exact [start, end) interval at the
  finest retained resolution, keeps the inspected timestamps fixed while telemetry continues,
  and reports honestly when only the same aggregate resolution is retained.
  Timeline charts use one fixed time scale with a persisted fill direction: Left (default)
  pins the recording start to the left edge so the trace grows right and the future stays blank;
  Center keeps the elapsed span centred in the fixed window; Right pins the newest sample to the
  right edge so history grows left and the past stays blank. All switch to the rolling window
  once the selected duration fills, only real recorded timestamps are labelled, and inspecting
  ignores the fill direction. A single retained aggregate renders instead of being reported as
  empty.
  Time range (1D, 1W, 1M and All) and presentation are dropdowns, with a separate Live
  button that switches to the live window or resumes a Live inspection; Combo opens a
  Customize Combo popup that assigns Bars, Line, Area, Dots or Dotted to each series (and
  an optional overlay for a single series), saved per page and keyed by metric id.
- The Activity page keeps a five-run summary with All/Completed/Partly completed/Failed
  filters and a paginated "Show all runs" cleanup history browser (25 per page).
- Process tables sort by CPU, memory, name, PID and GPU only; per-process battery
  sorting is not offered because Windows exposes no trustworthy per-process battery
  attribution here.
- The self-check stitches one full-page PNG per page from overlapping native viewport
  strips, and layout tests sweep every page's scroll range for stable heights and valid
  hit regions.
- Before a new program version opens local data, every existing profile file is copied
  and verified under `backups/`; a failed backup stops startup instead of overwriting.
- About offers a read-only Check for updates against the official GitHub Releases feed plus
  a View releases fallback; drafts, prereleases, wrong archive names and downgrades are
  refused. Download and install both require an explicit click; nothing updates in the
  background.
- Authenticated update manifests are verified with a pinned Ed25519 key (SPKI PEM), a
  detached 64-byte signature over the exact manifest bytes, stable x64 product/version/file
  shape, exact archive name and bounded sizes/hashes; only a strictly newer release is
  accepted.
- The update transaction journal records old/new program hashes, profile generations and
  phases (`prepared`, `swapped`, `committed`, `rolled-back`, `needs-manual`) with a startup
  recovery action; its fixed file is replaced atomically and a damaged journal is never
  overwritten.
- The update feed requires the archive, signed manifest and 64-byte signature together;
  downloads stay on approved GitHub HTTPS hosts, follow redirects manually, fetch and
  verify the manifest/signature first, and stage the archive by streaming it through
  SHA-256 into a verified temporary file before an atomic move.
- Update archives are extracted strictly in memory (exactly three regular root files,
  stored or bounded raw-DEFLATE, no links/paths/extra entries/ZIP64) and verified against
  the signed manifest; verified files are staged under the protected update folder with a
  `Prepared` journal written last.
- Protected update swap/readiness backend verifies staged and installed hashes, backs up
  old files, records `Swapped`/`Committed` durably and validates a private 60-second
  readiness signal; startup (GUI and scheduled launch) recovers pending updates before
  opening stores, restores old files on uncommitted swaps, blocks repeat offers of rolled
  back versions and stops with manual instructions when verification fails.
- About's Updates card offers Download update (fetches and verifies the signed manifest,
  signature and archive, then stages files) and Install and restart: a protected helper
  copy waits for this process to exit, performs the journaled swap, runs a trial-mode
  validation, commits on private readiness or restores the old pair and blocks the failed
  version; an installation lock prevents scheduled launches, the recorder service and
  normal launches from racing an update, and a lock left by an exited helper is cleared
  on the next start. Install first drains a running cleanup (up to 30 seconds), stops
  sampling and flushes metric and usage history before launching the helper, and aborts
  without replacing anything if a flush fails. Because active-recorder coordination is
  not yet proven, in-app Download and Install are off while the boot recorder service is
  registered (in any state, including stopped) or its registration is unreadable or names
  a different path; About then offers View releases and Recorder maintenance (opening
  Settings > Data & maintenance) instead. A trial still validates a leftover machine log
  read-only and never starts the service.
- Overview leads with Memory available (used of total), then CPU, Disk activity, Network
  download (with Upload), GPU, NPU and Battery; each card still opens its detail page. Its
  top-process list shows the busiest memory users (with CPU secondary), and process
  selection/protection looks up the entries on the current page.
  Two trend plots share the time controls, height strip, hover/zoom and inspected window:
  System activity (CPU and disk, 0-100%) and Network traffic (download and upload on one
  speed axis).
- The CPU page puts the CPU activity chart first, then processes using CPU, and the
  individual-cores grid last.
- The Memory page leads with a single Memory now capacity panel (In use/Available figures,
  used/available strip only for a consistent split, Updated time and four nested detail
  rows), followed by memory history and top processes by memory.
- The Network page leads with a single Network now panel showing Total (only when both
  directions exist in the same sample), Download and Upload rates, local Updated time and a
  nested Received/Sent transferred row, followed by the transfer chart and adapter list.
- The Storage page leads with a Storage now activity panel and a Drives panel with nested
  per-disk rows (model, volume capacity detail, health/temperature, busy value), followed
  by the disk-activity chart.
- The NPU page leads with one Activity panel (Updated time, Activity now with model or
  honest no-NPU text, large current percentage with 0%/<1%/No reading handling), then the
  utilization chart, NPU memory rows and device details.
- The GPU & devices page leads with a GPU now panel (activity percent and busiest task;
  graphics memory used and budget with meters), then the activity chart, engines, adapters
  and top processes.
- The Battery page leads with a Battery now panel (charge percent, AC/charging status,
  estimated remaining with Windows fallback, Updated time and mint meter), then the charge
  chart and nested Battery details rows without empty tracks.
- The CPU page leads with a CPU now panel (total percent, System and Programs parts, Updated
  time and blue meter), then the activity chart, top processes and per-core cards.
- Damaged or newer `settings.json`, `history.json`, `usage.json` or `activity.txt` files
  stay byte-for-byte intact in read-only recovery; saves, clears and new activity records
  are refused with a message instead of overwriting the original data with an empty file.
- In the Light theme outer group cards are softly tinted and nested rows, fields and
  secondary buttons are white, matching the Dark and AMOLED group/row separation.
- Settings shows one selected section at a time in a column capped at 880 DIP through a
  section picker that stays fixed with the heading and alert banner while the section body
  scrolls (Appearance first), remembering each section's scroll position for the session;
  hidden sections are not drawn, hit-tested or in the tab order, and search jumps select and
  reveal the owning section's row. The self-check captures Data & maintenance alongside the
  other Settings sections.
- Shared nested-row surfaces, selectable choice tiles, segmented segment styling, field
  and inset-panel surfaces and capsule controls are used across Settings, Cleanup,
  Schedule, Activity, monitor/history bar rows, process tables and dialog detail blocks for
  consistent group/row/control hierarchy.
- Settings hides its alert banner while there are no active alerts and shows it with the
  active count and Acknowledge action when an issue is open; an alert-count chip beside
  the pinned section picker also opens Alerts & quiet hours when active.
- Clear metric history, Clear usage history and Clear activity runs confirm before removing
  anything and say that exported files and local profile backups are not deleted.
- The optional boot recorder uses a versioned, checksummed machine-only sample log under
  ProgramData (no app names), a `--service` host loop that samples from boot, and a Settings
  card with explicit admin consent to turn on, Start/Stop, Remove registration and Delete
  recorder data controls (off by default).
- The Network page chart plots Receive, Send and a combined Total series; a bucket missing
  either direction stays a gap rather than under-reporting the total.
- Settings groups its controls into six sections with a compact jump bar: Appearance & display,
  Charts, Edge rail, Alerts & quiet hours, Schedule, and Data & maintenance. The Charts card
  offers the three fill-direction tiles (Left, Center, Right) with small labelled diagrams of
  each fixed-scale mode and the shared chart height with minus, plus and Reset. Data &
  maintenance includes "Keep reading history" with All (default), 1 year, 6 months and
  3 months; a shorter choice trims stored metric readings older than that window. The
  storage note shows stored size and oldest date, and a warning at 64 MB offers to open
  the retention control without deleting anything.
- The first launch shows a short welcome popup, then asks how long reading history should be
  kept. Keeping everything is the default; choosing "Change in Settings" opens the control.
  The first step of the answer is remembered so the popup does not return every launch.
- After an update, a short "What's new" notice appears once and is remembered by its notice
  identifier (`whatsNewSeen` in `settings.json`). Settings → Data & maintenance has "Show
  welcome again" and "Show what's new" buttons to replay either popup.
- Scales the app interface (App UI scale, 80-150%), app text (80-125%) and rail text
  (Rail text scale, 80-140%) independently from Settings, remembered separately from
  the rail size.
- Keeps a compact floating rail at the screen edge with CPU, GPU, memory, disk, battery and
  network readings, Ring/Bar/Graph styles, motion variants, rail theme presets, gradient
  rings, per-ring and per-disc accent colors, item visibility and order, timing controls,
  a music panel and a settings sheet; it stays hidden until the pointer reaches the edge
  and scrolls when more than four items are enabled.
- Records a complete local usage archive (foreground apps, sessions, battery sessions and
  metric day summaries) with calendar browsing, day timelines, search, sorting and JSON/CSV
  export, separate from cleanup Activity and metric history. Usage history opens on the
  latest recorded archive day (or today when there is no history); browsing calendar months
  changes only the visible month until a date is selected; calendar dots and the selected-day
  summary share the merged archive/metric-history recorded-day index (the newest recorded
  day is labelled "Latest recorded day"), and Recent comparison follows the selected day
  against the day before with formatted durations and no Metric samples row.
- Copies a diagnostics description that contains no user name, computer name, path or
  list of running programs.
- Can copy the operation selection and the start-with-Windows choice from Windows Memory
  Cleaner, after showing you what would be taken. The other program is only read, never
  changed.

## What it does not do

- No "boost", no "speed up", no promise that lower used RAM means a faster PC. Windows
  uses spare memory for cache and reclaims it when it needs to; freeing it can cause
  later disk I/O and applications reloading pages.
- No registry cleaner, no driver or service changes, no disk cleanup, no game mode, and no
  animated or cloud dashboard.
- No telemetry, no cloud service, no account, no ads, and no AI features.
- Not a general-purpose Task Manager replacement; process rows offer Protect/Unprotect,
  Start another copy, Stop, Restart and Explorer Restart with fail-closed safety checks,
  confirmation and audit logging. Settings also accepts a validated executable name for
  the protected list and lists custom protected names with Remove buttons.

## Requirements

- Windows 11, build 22000 or later, x64.
- An administrator account, and permission to approve the elevation prompt once when the
  program starts.
- Nothing else: the download is one executable with no runtime to install.

## Installing

There is no installer. A release is a ZIP containing `NorlithCleaner.exe`, `LICENSE` and
`NOTICE`. Extract it to a folder you own that is not inside another program's folder, and
run `NorlithCleaner.exe`.

Windows does not know who published the executable, because it is not code-signed, so Windows
may show a SmartScreen warning: choose **More info**, check that the publisher line reads
**Unknown publisher**, and choose **Run anyway**. Whether that dialog appears depends on the
machine's policy and on the download's reputation; a machine whose policy blocks unknown
apps refuses the executable outright. The download also carries a mark that Windows puts on
files from the internet; if Windows refuses to start the executable at all, right-click the
ZIP, open **Properties**, tick **Unblock**, and extract it again.

Windows 11 has a second gate, Smart App Control, and where it is on it can block a program it
has no reputation for before the program starts. It offers no way to allow a single program
through. If you see that block, you can turn Smart App Control off in
**Windows Security → App & browser control**, and turn it back on in the same place when you
are done; recent Windows versions no longer need a reinstall for that. The other choice is
to wait for a signed build. This release is not signed.

Windows then asks for elevation once, showing the same unknown publisher. The operations
change system-wide memory state, which needs administrator rights. That is the only prompt
the program raises.

The program is one executable with nothing to unpack or install, so the first start is as quick
as any later one. Nothing is written to Program Files, and the program writes nothing to the
registry itself: apart from its settings folder and the temporary definition described below,
the only thing outside the program's folders is a sign-in task, and only if you turn that on.
Task Scheduler keeps its own record of that task, and removing the task removes it. Registering
it passes a definition through a temporary file named `%TEMP%\norlith-task-<guid>.xml`, which
is deleted after the attempt, whether Task Scheduler accepted it or not. The exception is a
process that ends between writing the file and deleting it, or a delete that itself fails.

The release page also has `SHA256SUMS.txt`. It contains the SHA-256 of the ZIP, not of the
executable inside it, so compare it before extracting:

```powershell
Get-FileHash .\NorlithCleaner-<version>-win-x64.zip -Algorithm SHA256
```

If the hash does not match the line in `SHA256SUMS.txt`, delete the download and do not run
it.

Turning on **Start with Windows** in Settings registers a sign-in task that runs elevated,
so signing in on an administrator account does not raise a second prompt.

## Removing it

1. Turn off **Start with Windows** in Settings. That deletes the sign-in task.
2. Choose **Exit** from the notification-area menu.
3. Delete the folder you extracted, and `%LOCALAPPDATA%\Norlith Cleaner`, which holds
   `settings.json`.

Deleting the program's folder while **Start with Windows** is still on leaves the sign-in
task pointing at a file that no longer exists, and Task Scheduler reports a failed task at
each sign-in. The task is named `Norlith Cleaner (<account>)`, using the account's short
name, such as `Norlith Cleaner (alex)`; delete it in Task Scheduler's library. Extracting
a new copy somewhere else does not remove it: the Settings page reports the setting as off,
because the task still points at the old file, and turning the toggle on replaces the task
with one for the new folder instead of deleting anything.

The program itself is not installed anywhere else: there is no service, no driver, and no
uninstaller to run.

## Built with

- Rust, in one Cargo workspace for the program, its rail, the core and the probe
- Direct2D, DirectComposition and DirectWrite through the `windows` crate
- Native Win32 and NT calls isolated behind one platform layer

## Building

Builds, tests and packaging run in GitHub Actions. See
[`.github/workflows/ci.yml`](.github/workflows/ci.yml) and
[`.github/workflows/release.yml`](.github/workflows/release.yml). The project expects no
local toolchain, and no release artifact comes from a developer machine.

Bundled Lucide and Tabler icon geometry in `crates/app/src/ui/icon_data.rs` is generated by
[`tools/gen_icons.mjs`](tools/gen_icons.mjs) from Iconify's SVG API; the script holds the
icon-name-to-slug mapping. Run `node tools/gen_icons.mjs` from the repository root with
Node.js 18 or newer and the `svgpath` package installed (`npm install --no-save svgpath`).
It does not touch the build; the generated file is committed.

A release is made by pushing a tag:

```text
git tag v1.0.0
git push origin v1.0.0
```

The workflow builds and tests the single-file executable, and writes
`NorlithCleaner-<version>-win-x64.zip` and `SHA256SUMS.txt`. For a stable tag it also writes
`NorlithCleaner-<version>-win-x64.manifest.json` and creates a draft GitHub release with
those three files. A tag with a suffix such as `v1.0.0-beta.1` publishes a pre-release
without an update manifest, because the update feed never offers prereleases. Before it
builds anything it refuses a commit that is not part of `main`, or whose CI run for that
exact commit — the workflow file itself, triggered by a push — has not finished and passed.
It also refuses to publish if the tag no longer points at the commit it tested.

The workflow also starts the published executable on the runner, proves its window appears
and answers, adds the notification-area icon and checks that it returns after the message
Explorer sends, closes the window, and saves a picture of each page. It then opens
Settings twice, starting with no settings file — once with a sign-in task registered and once
with it removed — and checks that the file records the machine's answer both times. What it
cannot cover is Windows 11 itself: a real Explorer restart, signing in, sleep and resume, a
long run with the window open. So a release candidate also goes through
[`docs/RELEASE-CHECKLIST.md`](docs/RELEASE-CHECKLIST.md) on a real Windows 11 machine
before the first stable release.

### Signing a stable update

The release workflow never receives the private Ed25519 key. Fetch
`NorlithCleaner-<version>-win-x64.manifest.json` from the draft release or the
`norlithcleaner-update-release` workflow artifact, check that the archive hash matches
`SHA256SUMS.txt`, then sign those exact manifest bytes offline with Node.js 18 or newer:

```text
node tools/update_signature.mjs sign NorlithCleaner-1.0.0-win-x64.manifest.json <private-key.pem> NorlithCleaner-1.0.0-win-x64.zip.sig
```

Convert the 64-byte signature to base64 and run the **Finalize signed release** workflow with
the stable tag and that string:

```text
[Convert]::ToBase64String([IO.File]::ReadAllBytes('NorlithCleaner-1.0.0-win-x64.zip.sig'))
```

The workflow checks the draft assets, verifies the signature against
`crates/app/update-signing-public-key.pem`, uploads the `.sig` asset, and publishes the
draft. To check a signature locally without the private key, run
`node tools/update_signature.mjs verify NorlithCleaner-1.0.0-win-x64.manifest.json NorlithCleaner-1.0.0-win-x64.zip.sig --tag v1.0.0`.
A draft that does not pass verification stays unpublished.

## Licence

GNU General Public License v3.0. See [LICENSE](LICENSE). Because this is derived from a
GPL-3.0 project, the corresponding source for every distributed binary is published
here. See [NOTICE](NOTICE) for attribution and [PROVENANCE.md](PROVENANCE.md) for what
came from where.
