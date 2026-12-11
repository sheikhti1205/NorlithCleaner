# 02 — Technical architecture

## 1. Architecture goals

1. UI responsiveness must not depend on memory-operation duration.
2. Native Windows APIs must be isolated and independently testable.
3. No synchronous cross-thread UI dispatch while holding locks.
4. One optimization at a time.
5. App remains unelevated by default.
6. Every operation reports a structured result, including native error codes.
7. Tray, settings, monitoring, and update infrastructure must not be entangled with the memory engine.
8. The original simple user experience must remain possible even as internals are modernised.

## 2. Proposed solution layout

```text
MemoryCleaner.sln
├── src/
│   ├── MemoryCleaner.App/                 # WinUI 3 executable
│   │   ├── App.xaml
│   │   ├── App.xaml.cs
│   │   ├── Views/
│   │   ├── ViewModels/
│   │   ├── Controls/
│   │   ├── Converters/
│   │   ├── Assets/
│   │   └── Composition/
│   │
│   ├── MemoryCleaner.Application/          # Use cases and orchestration
│   │   ├── Abstractions/
│   │   ├── UseCases/
│   │   ├── Optimization/
│   │   ├── Monitoring/
│   │   └── Policies/
│   │
│   ├── MemoryCleaner.Core/                 # Platform-neutral models/rules
│   │   ├── Models/
│   │   ├── Results/
│   │   ├── Settings/
│   │   └── Validation/
│   │
│   ├── MemoryCleaner.Windows/              # Windows-specific adapters
│   │   ├── Native/
│   │   ├── Memory/
│   │   ├── Processes/
│   │   ├── Privileges/
│   │   ├── Tray/
│   │   └── Startup/
│   │
│   ├── MemoryCleaner.Broker/               # Optional elevated helper
│   │   └── IPC/
│   │
│   └── MemoryCleaner.Diagnostics/          # Local diagnostics and export
│
├── tests/
│   ├── MemoryCleaner.Core.Tests/
│   ├── MemoryCleaner.Application.Tests/
│   ├── MemoryCleaner.Windows.Tests/
│   ├── MemoryCleaner.IntegrationTests/
│   └── MemoryCleaner.UiSmokeTests/
│
├── packaging/
│   ├── MSIX/
│   └── AppInstaller/
├── docs/
└── .github/workflows/
```

Do not create every project mechanically on day one. The initial compatibility spike may start with a single WinUI app and a small Core library. Split projects when their boundaries are proven.

## 3. Dependency direction

```mermaid
flowchart TD
    UI["WinUI 3 App"] --> APP["Application / Use Cases"]
    APP --> CORE["Core Models and Policies"]
    APP --> WIN["Windows Platform Adapters"]
    WIN --> API["Win32 / Windows APIs"]
    APP --> DIAG["Diagnostics"]
    WIN -. only privileged calls .-> BROKER["Optional Elevated Broker"]
    BROKER --> API
```

Rules:

- Core must not reference WinUI, Windows App SDK UI controls, registry, or native handles.
- Application defines interfaces; Windows implements them.
- UI consumes Application interfaces and view models.
- Windows interop structures and P/Invoke declarations stay inside `MemoryCleaner.Windows.Native`.
- Broker is optional and introduced only after an operation/privilege matrix proves it is needed.
- No memory-engine class should call `DispatcherQueue`, `Window`, `NotifyIcon`, or a view model.

## 4. Key abstractions

Suggested contracts (names are illustrative; final API design belongs to implementation):

```csharp
public interface IMemorySnapshotProvider
{
    ValueTask<MemorySnapshot> GetSnapshotAsync(
        CancellationToken cancellationToken);
}

public interface IMemoryOperation
{
    MemoryOperationId Id { get; }
    MemoryOperationRisk Risk { get; }

    ValueTask<MemoryOperationResult> ExecuteAsync(
        MemoryOperationContext context,
        CancellationToken cancellationToken);
}

public interface IOptimizationCoordinator
{
    Task<OptimizationRunResult> RunAsync(
        OptimizationProfile profile,
        IProgress<OptimizationProgress> progress,
        CancellationToken cancellationToken);
}
```

Use immutable snapshot/result models. Do not expose raw native handles outside the Windows adapter.

## 5. Monitoring model

- Use a cancellation-aware `PeriodicTimer` loop.
- Initial sampling interval: 2 seconds; UI updates can be coalesced to at most once per second.
- A bounded channel of capacity 1 may be used for snapshots, dropping stale intermediate samples rather than queuing unbounded UI work.
- Publish immutable `MemorySnapshot` objects.
- UI updates use `DispatcherQueue.TryEnqueue`; never block a worker waiting for the UI thread.
- Do not hold a monitor/lock while enqueueing UI work.
- Stop loops before disposing their dependencies.
- Avoid `Thread.Sleep`, `.Wait()`, `.Result`, unbounded `Task.Run`, and `Dispatcher.Invoke` in the monitoring path.

## 6. Optimization orchestration

Use a single-flight coordinator:

1. Acquire an async operation gate (`SemaphoreSlim` or equivalent).
2. Reject or coalesce a second request; never start a second system-wide cleanup concurrently.
3. Validate selected operations and required privilege.
4. Capture a before snapshot.
5. Run each selected operation sequentially with progress.
6. Check cancellation between operations.
7. Capture an after snapshot.
8. Return per-operation results and before/after observations.
9. Release the gate in `finally`.

Native calls may not be cancellable once entered. The UI must say “Finishing current operation” rather than pretending cancellation instantly interrupts a native call.

Never run synchronous native work on the UI thread.

## 7. Threading and deadlock rules

Hard rules:

- No blocking Dispatcher calls.
- No UI dispatch while holding a lock.
- No locks held across `await`.
- UI-owned WinUI objects are touched only on the UI thread.
- Tray shell calls are serialised inside the tray adapter.
- Dispose is idempotent.
- Cancellation tokens are captured before their source is disposed.
- Every timer, event subscription, process handle, icon handle and native allocation has an explicit owner and cleanup path.
- Do not use `async void` except framework event handlers; catch and log exceptions at those boundaries.
- Every background loop has a bounded delay even when the app is busy or an operation is active.

## 8. Settings and state

Use versioned JSON in the packaged app's local data folder. Do not write new settings to HKLM.

Suggested settings groups:

- Appearance: system/light/dark, accent behaviour, compact mode.
- General: start with Windows, close-to-tray, notification preference.
- Optimization: selected operations, profile, auto-optimization enabled/disabled.
- Automation: threshold, cooldown, hysteresis.
- Exclusions: process names or stable identifiers where appropriate.
- Diagnostics: log level and export controls.

Requirements:

- Include `schemaVersion`.
- Validate every loaded value and clamp numeric ranges.
- Write atomically (temporary file then replace).
- Keep a migration function for future schema changes.
- Optional legacy import reads original settings only after user consent.
- Never silently import old auto-cleaning or aggressive operation settings.

## 9. Single-instance and lifecycle

Use Windows App SDK app lifecycle/single-instance APIs where they are stable and suitable. Redirect activation to the existing instance. Ensure startup arguments cannot invoke arbitrary native operations.

Window close behaviour:

- Default close exits cleanly unless user explicitly enables close-to-tray.
- If close-to-tray is enabled, tray menu must include “Open” and “Exit”.
- “Exit” always performs a complete shutdown.
- Taskbar/Explorer restart must recreate the tray icon.
- App update/restart must not leave stale tray icons or duplicate processes.

## 10. Optional elevated broker

Do not make the whole app require administrator rights.

First inventory which legacy operations actually require elevation on supported Windows 11 builds. If a separate broker is needed:

- Launch only after an explicit user action and UAC consent.
- Use a signed executable.
- Use a one-shot, narrowly scoped request protocol.
- Authenticate the named pipe with current-user SID ACLs.
- Validate operation IDs and parameters; never accept arbitrary commands or paths.
- Return structured results and native error codes.
- Do not expose a general-purpose elevated RPC server.
- Shut down after the operation.
- Do not install a persistent service in the initial product.

If a broker adds more risk/complexity than a direct one-shot elevated helper, document the trade-off before implementation.

## 11. Tray adapter

Implement `ITrayIconService` using `Shell_NotifyIcon` behind a dedicated Windows adapter.

Must handle:

- Add/modify/delete icon lifecycle.
- Explorer restart (`TaskbarCreated`).
- Tooltip and state updates.
- Context menu: Open, Optimize, Settings (optional), Exit.
- High-DPI icon assets and correct handle disposal.
- Duplicate icon prevention.
- Window/app shutdown and restart.
- Shell API failures without freezing the main app.

Do not place tray logic inside a view model or memory service.
