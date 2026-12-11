# Norlith Cleaner

A small Windows 11 utility that shows physical memory and runs the memory-maintenance
operations you choose. One window, one obvious action, no dashboard.

Norlith Cleaner is an independent community successor to
[Windows Memory Cleaner](https://github.com/IgorMundstein/WinMemoryCleaner) by Igor
Mundstein. It is not affiliated with or endorsed by the original author.

## Status

No release yet. The program builds, all eight memory operations are run on every build with
what each one returned, the tests pass in GitHub Actions, and every build starts the
published executable on the runner, proves its window appears and answers, closes it, and
captures each page as a picture that is attached to the run. What that does not cover is
Windows 11 itself: the runner is Windows Server, so the first person to use the tray icon,
sign out and back in, or see it on a real desktop will be the one who installs the first
release candidate. Treat the repository as pre-release until a release exists here.

## What it does

- Shows installed, in-use and available physical memory, plus virtual-memory commit.
- Runs a selectable set of Windows memory-maintenance operations, one run at a time.
- Reports what each operation actually did, including the native status code when one
  fails.
- Sits in the notification area if you want it to, and can start with Windows.
- Copies a diagnostics description that contains no user name, computer name, path or
  list of running programs.
- Can copy the operation selection and the start-with-Windows choice from Windows Memory
  Cleaner, after showing you what would be taken. The other program is only read, never
  changed.

## What it does not do

- No "boost", no "speed up", no promise that lower used RAM means a faster PC. Windows
  uses spare memory for cache and reclaims it when it needs to; freeing it can cause
  later disk I/O and applications reloading pages.
- No process killer, no registry cleaner, no driver or service changes, no disk
  cleanup, no CPU/GPU monitoring, no game mode.
- No telemetry, no cloud service, no account, no ads, no AI.
- Not a Task Manager replacement.

## Requirements

- Windows 11, build 22000 or later, x64.
- An administrator account, and permission to approve the elevation prompt once when the
  program starts.
- Nothing else: the download carries its own .NET runtime and Windows App SDK.

## Installing

There is no installer. A release is a ZIP containing one executable and the two licence
texts. Extract it anywhere that is not inside another program's folder, run
`NorlithCleaner.exe`, and accept the elevation prompt.

Windows will show a SmartScreen warning because the executable is not signed. No free
signing route is in place for this project, so the warning is expected; the build ships a
SHA-256 checksum you can compare. If that is not acceptable to you, do not run it, and
please do not ask others to.

Turning on **Start with Windows** in Settings registers a sign-in task that runs elevated,
so signing in on an administrator account does not raise a second prompt.

## Built with

- WinUI 3 on the Windows App SDK
- .NET 11 and C#
- Native Win32 and NT calls isolated behind one platform layer

## Building

Builds, tests and packaging run in GitHub Actions. See
[`.github/workflows/ci.yml`](.github/workflows/ci.yml) and
[`.github/workflows/release.yml`](.github/workflows/release.yml). The project expects no
local toolchain, and no release artifact comes from a developer machine.

A release is made by pushing a tag:

```text
git tag v1.0.0
git push origin v1.0.0
```

The workflow builds, tests, publishes the single-file executable, writes
`NorlithCleaner-<version>-win-x64.zip` and `SHA256SUMS.txt`, and attaches both to a
GitHub release. A tag with a suffix such as `v1.0.0-beta.1` produces a pre-release. It
refuses a commit whose CI run has not passed, so the first thing a release does is check
that the commit it is about to publish is one that already built.

The workflow also starts the published executable on the runner, proves its window appears
and answers, closes it, and saves a picture of each page. What it cannot cover is Windows 11
itself: the tray icon over a real Explorer restart, signing in, sleep and resume, a long run
with the window open. So a release candidate also goes through
[`docs/RELEASE-CHECKLIST.md`](docs/RELEASE-CHECKLIST.md) on a real Windows 11 machine
before the tag is pushed.

## Licence

GNU General Public License v3.0. See [LICENSE](LICENSE). Because this is derived from a
GPL-3.0 project, the corresponding source for every distributed binary is published
here. See [NOTICE](NOTICE) for attribution and [PROVENANCE.md](PROVENANCE.md) for what
came from where.
