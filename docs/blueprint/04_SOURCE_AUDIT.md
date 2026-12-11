# 04 — Original-source audit and migration map

**Source reviewed:** `IgorMundstein/WinMemoryCleaner` and selected public forks/PRs  
**Review type:** Source/repository inspection  
**Runtime validation:** Not performed as part of this audit

## 1. Upstream and related repositories

- Original: https://github.com/IgorMundstein/WinMemoryCleaner
- Enhanced fork: https://github.com/Pulok-Akibuzzaman/WinMemoryCleanerEnhanced
- Community continuation: https://github.com/shabhui/WinMemoryCleaner-Community

Recommendation: use the original repository as the provenance anchor, then review and selectively port fixes from forks and proposed PRs. Do not blindly base the new project on a fork whose updater, signing and repository identity still point at upstream.

The community continuation has broadened into a more feature-heavy monitoring utility. It is useful for research, but its expanded scope is not the product direction selected here.

## 2. Relevant issues and proposed fixes

Review these before implementing equivalent fixes; check their current state at the time of work.

| Reference | Topic | Relevance |
|---|---|---|
| Issue #183 | Intermittent freezing | Reliability report |
| Issue #190 | App hangs frequently | Reliability report |
| Issue #192 | Highly unstable after long run / optimization | Strong long-duration test case |
| Issue #211 | Stuck on Optimize | Optimization deadlock/hang scenario |
| PR #184 | GUI responsiveness and window state | Review UI-thread and window lifecycle changes |
| PR #195 | Resource/concurrency safety | Review operation serialization and disposal |
| PR #204 | Tray notification deadlock / monitor busy-spin | High-priority source fix |
| PR #212 | UI-thread blocking and potential deadlocks | Review alongside #204 |
| PR #203 | .NET modernization proposal | Research only; not a drop-in migration plan |

Links:
- https://github.com/IgorMundstein/WinMemoryCleaner/issues/183
- https://github.com/IgorMundstein/WinMemoryCleaner/issues/190
- https://github.com/IgorMundstein/WinMemoryCleaner/issues/192
- https://github.com/IgorMundstein/WinMemoryCleaner/issues/211
- https://github.com/IgorMundstein/WinMemoryCleaner/pull/184
- https://github.com/IgorMundstein/WinMemoryCleaner/pull/195
- https://github.com/IgorMundstein/WinMemoryCleaner/pull/204
- https://github.com/IgorMundstein/WinMemoryCleaner/pull/212
- https://github.com/IgorMundstein/WinMemoryCleaner/pull/203

Do not assume any PR remains open, is merged, or is compatible with the current default branch without checking it again.

## 3. Concrete source findings

### A. NotificationService cross-thread deadlock risk

Original file: `src/Service/NotificationService.cs`.

The inspected implementation uses a disposal lock in the notification/tray update path and synchronously marshals work to the WPF dispatcher. The tray rotation timer callback also interacts with the same disposal state/lock.

This creates an AB-BA lock/dispatcher cycle:

1. Background worker holds a lock and synchronously waits for the UI dispatcher.
2. UI dispatcher callback waits for the lock.
3. Neither side can progress.

This matches the tray deadlock investigation described in PR #204.

**New design:** no synchronous dispatcher calls; no lock held during UI dispatch; UI-owned tray/window state is serialized inside its adapter; immutable update requests are enqueued asynchronously.

### B. Monitoring busy-spin

Original file: `src/ViewModel/MainViewModel.cs`.

The monitoring loops need an unconditional wait even when the app is busy. A `continue` before the wait can bypass the delay and spin while optimization is active.

**New design:** cancellation-aware `PeriodicTimer` or `WaitForNextTickAsync`; always bounded; busy state skips work, never the delay. Add a regression test proving the loop does not consume a CPU core during a long optimization.

### C. Legacy framework and language level

Original project: `src/WinMemoryCleaner.csproj`.

The inspected project targets .NET Framework 4.0 and C# language version 4. The new project should not incrementally patch this old project file. Create a new WinUI 3 solution and migrate behaviour deliberately.

### D. Working-set trimming is disruptive

Original file: `src/Service/ComputerService.cs`.

The working-set path can enumerate processes and call `EmptyWorkingSet`, with an alternate system-wide operation when no exclusion list is configured.

This can cause applications to fault pages back in and may increase latency. It needs process protection, per-process error handling, exclusion rules, clear warnings and dedicated tests.

### E. Aggressive default operation selection

Original file: `src/Core/Settings.cs`.

The default memory-area selection includes multiple cache/page-list/working-set operations. Do not carry this default forward without a fresh safety review. Preserve all operations, but make the initial profile conservative and leave high-impact operations opt-in.

### F. Updater is repository-coupled

Original file: `src/Core/Constants.cs` and `src/Core/Updater.cs`.

The inspected updater uses hard-coded GitHub repository/raw-content/release URLs and a `WebClient`-based asynchronous download flow. The Enhanced fork's inspected constants still referenced the original IgorMundstein repository for version information and downloads.

**New design:** remove inherited updater code. Use MSIX/App Installer or Store/WinGet distribution. If a custom updater is ever added, it must verify signed artifacts and use the new project's own release metadata.

### G. Existing integration tests are not sufficient

Original file: `src/Test/IntegrationTests.cs`.

Some tests catch and ignore exceptions around memory operations. That does not prove an operation succeeded and can allow false-positive tests.

**New design:** mock native adapters for core tests; real Windows integration tests with explicit expected status; no blanket catch-and-ignore assertions.

## 4. Migration map

| Original area | New destination | Migration rule |
|---|---|---|
| `App.xaml.cs` | App lifecycle / composition | Rebuild for WinUI 3 lifecycle; do not copy WPF lifecycle code |
| `ViewModel/MainViewModel.cs` | Application use cases + view models | Split UI state, monitoring and orchestration |
| `Service/ComputerService.cs` | Windows memory-operation adapters | Port one operation at a time; validate native calls |
| `Service/NotificationService.cs` | Tray + notification adapters | Rewrite threading/lifecycle around Win32 tray adapter |
| `Core/Settings.cs` | Versioned settings store | JSON, validation, optional user-approved import |
| `Core/Updater.cs` | Packaging/update channel | Replace; do not port WebClient updater |
| `Constants.cs` | Product metadata/options | New identity; no upstream URL leakage |
| `Test/IntegrationTests.cs` | New unit/integration suites | Replace catch-and-ignore tests |
| WPF XAML/views | WinUI 3 XAML | Recreate deliberately; preserve simple UX, not old layout internals |

## 5. Fork patch policy

For each candidate patch:

1. Check its current PR/commit state.
2. Read the full diff, not only the title.
3. Identify changed files and behavioural side effects.
4. Port the smallest necessary change into the new architecture.
5. Add a regression test before marking the issue fixed.
6. Preserve attribution and licence notices.
7. Record source commit, patch/PR URL and local commit in `docs/PROVENANCE.md`.

Do not copy a whole fork's release workflow or product constants without auditing them.
