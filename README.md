# Norlith Cleaner

A small Windows 11 utility that shows physical memory and runs the memory-maintenance
operations you choose. One window, one obvious action, no dashboard.

Norlith Cleaner is an independent community successor to
[Windows Memory Cleaner](https://github.com/IgorMundstein/WinMemoryCleaner) by Igor
Mundstein. It is not affiliated with or endorsed by the original author.

## Status

Early. The repository is at Phase 0–1 of the implementation plan: provenance,
licensing and the build pipeline. There is no release, no installer and no binary
yet. Do not expect anything to run.

## What it does

- Shows installed, in-use and available physical memory, plus virtual-memory commit.
- Runs a selectable set of Windows memory-maintenance operations, one run at a time.
- Reports what each operation actually did, including native error codes.
- Sits in the notification area if you want it to, and can start with Windows.

## What it does not do

- No "boost", no "speed up", no promise that lower used RAM means a faster PC. Windows
  uses spare memory for cache and reclaims it when it needs to; freeing it can cause
  later disk I/O and applications reloading pages.
- No process killer, no registry cleaner, no driver or service changes, no disk
  cleanup, no CPU/GPU monitoring, no game mode.
- No telemetry, no cloud service, no account, no ads, no AI.
- Not a Task Manager replacement.

## Requirements

- Windows 11 25H2 (build 26200) or later, x64.
- Nothing else. The distributed build carries its own runtime.

## Built with

- WinUI 3 on the Windows App SDK
- .NET 11 and C#
- Native Win32 and NT calls isolated behind one platform layer

## Building

Builds and tests run in GitHub Actions. See
[`.github/workflows/ci.yml`](.github/workflows/ci.yml). The project does not expect a
local toolchain, and no release artifact is produced from a developer machine.

## Licence

GNU General Public License v3.0. See [LICENSE](LICENSE). Because this is derived from a
GPL-3.0 project, the corresponding source for every distributed binary is published
here. See [NOTICE](NOTICE) for attribution and [PROVENANCE.md](PROVENANCE.md) for what
came from where.
