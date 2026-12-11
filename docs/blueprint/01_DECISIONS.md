# 01 — Product and platform decisions

## 1. Product definition

A small, trustworthy Windows 11 memory utility that gives users a clear view of physical memory and a simple way to invoke selected memory-maintenance operations.

### Product promise

- Native Windows experience.
- Simple main screen and one obvious primary action.
- Clear description of what each cleanup operation does.
- No exaggerated “boost”, “speed up”, or “free X GB permanently” claims.
- Stable tray/background behaviour.
- No unnecessary dashboards, accounts, cloud services, telemetry, AI, ads, or bundled extras.

### Non-goals

- Cross-platform support.
- Process manager or task-manager replacement.
- CPU/GPU/FPS monitoring suite.
- Automatic “gaming optimisation”.
- Driver, registry, startup, disk, or junk-file cleaner.
- Always-running privileged Windows service.
- Web/Electron/Tauri interface.

## 2. Platform decision

**Windows 11 only.**

Initial minimum target: Windows 11 25H2, build 26200. The primary release validation target is Windows 11 26H2, build 26300. Validate 26H1 separately where relevant hardware is available; do not depend on 26H1-only APIs.

Older Windows 11 releases may technically run the app, but are outside the initial support promise unless the project explicitly expands the matrix. Windows 11 24H2 Home/Pro reached end of servicing in October 2026, so it is not the baseline.

Runtime checks must be used for optional Windows APIs. Never assume that compiling against a newer Windows SDK means every target device exposes every API.

## 3. UI and runtime decision

### Selected

- WinUI 3 + XAML.
- Windows App SDK 2.7.0 stable starting point.
- C# / .NET 11 stable as first choice.
- Windows SDK 10.0.28000.2957 as the initial SDK candidate, subject to the installed Visual Studio toolchain and target-framework validation.
- MVVM with CommunityToolkit.Mvvm.
- Microsoft.Extensions.Hosting / dependency injection only where it simplifies lifecycle and service ownership.
- Native Win32 interop for system-tray integration and operations that require it.

### Mandatory compatibility spike

Before creating the full solution, make a minimal WinUI 3 packaged app that proves:

1. Windows App SDK 2.7.0 restores and builds against .NET 11.
2. The app launches on Windows 11 25H2 and 26H2.
3. MSIX packaging works for x64.
4. A basic WinUI window, theme switching, app lifecycle and settings persistence work.
5. The chosen SDK is supported by the stable toolchain and not an experimental channel.

If a critical dependency does not support .NET 11 cleanly, use .NET 10 LTS rather than introducing preview packages or custom hacks. Record the decision in an ADR and revisit on a planned cadence.

### Servicing policy

- Pin stable versions centrally.
- Do not use experimental Windows App SDK APIs in production.
- Review Windows App SDK servicing status monthly.
- Upgrade before the current servicing line reaches end of servicing.
- Apply .NET security/reliability patches promptly.
- Review the next .NET LTS release when it becomes stable; upgrade only after compatibility and regression tests pass.

## 4. Architecture decisions

| Decision | Choice | Reason |
|---|---|---|
| UI | WinUI 3 | Native Windows desktop UI and Fluent controls |
| UI pattern | MVVM | Separates views from behaviour and enables tests |
| Engine | Independent Core + Windows adapter | UI can change without changing native memory operations |
| Native calls | Isolated P/Invoke layer | Centralises unsafe/undocumented API boundaries |
| Elevated work | Explicit, per-operation elevation only when required | Avoid running the whole app as administrator |
| Background monitoring | Cancellation-aware async loops / PeriodicTimer | Avoid busy-spin and blocking UI |
| Concurrency | Single-flight optimization coordinator | Prevent overlapping system-wide operations |
| Settings | Versioned JSON in app-local data | Avoid new registry coupling and support migration |
| Logs | Structured rolling local logs | Diagnose hangs without cloud telemetry |
| Tray | Dedicated Win32 shell-notification adapter | Retains tray behaviour without coupling to UI controls |
| Installer | MSIX first | Native installation, identity, updates and clean uninstall |
| CI | Windows builds plus Windows 11 runtime test machines | Native APIs require Windows validation |

## 5. Product identity

- Public name: **TBD**.
- Publisher identity and package publisher string: **TBD**.
- New app icon and visual identity: create separately.
- Do not use Igor Mundstein's name as the new product's author.
- Preserve original copyright and GPL-3.0 attribution for code derived from the original.
- Describe the project as an independent community successor/fork where appropriate; do not imply official endorsement.

## 6. Licensing

The original repository identifies GPL-3.0. If original implementation code or derivative code is reused, preserve its licence and notices and satisfy the applicable GPL-3.0 distribution/source obligations. Keep a provenance record for every imported patch or file. This is an engineering note, not legal advice.
