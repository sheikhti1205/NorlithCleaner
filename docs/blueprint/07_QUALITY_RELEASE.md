# 07 — Quality, security, packaging and release

## 1. Test layers

### Core unit tests

- Memory percentage and byte conversions.
- Metric labels and non-overlapping categories.
- Threshold and hysteresis logic.
- Cooldown behaviour.
- Settings schema migration and validation.
- Profile validation.
- Operation ordering and result aggregation.

### Application tests

- Single-flight concurrency.
- Cancellation between operations.
- Failure isolation.
- No overlapping automatic/manual runs.
- Background monitor cancellation.
- Shutdown while monitoring or optimizing.
- Stale snapshot coalescing.

### Windows integration tests

Run only in disposable Windows 11 test environments. Never run system-wide memory operations in a developer's daily environment as part of automated tests.

Test:
- Each native operation independently.
- Privilege present/absent and UAC cancellation.
- Process-exited and access-denied races.
- x64 structure sizes and handles.
- ARM64 only after dedicated validation.
- Explorer restart and tray recreation.
- Sleep/resume.
- User logoff/shutdown.
- Install, update, rollback and uninstall.

### UI smoke tests

Use UI Automation against packaged builds. Select and validate a stable automation library only after a WinUI 3 proof-of-concept. Do not build a test strategy around deprecated tooling without checking its support status.

## 2. Mandatory regression scenarios

- Tray icon update while optimization is running.
- Close window while monitor is updating.
- Exit from tray during optimization.
- Repeated optimize clicks.
- Auto threshold reached during a manual run.
- System enters sleep during monitoring.
- Explorer.exe restarts.
- A process exits during working-set enumeration.
- Access denied on one process.
- Native API reports unsupported operation.
- Settings file is malformed or from an older schema.
- Update/restart while the app is minimized to tray.

## 3. Soak and performance gates

Provisional budgets; baseline them on real Windows 11 hardware before treating them as hard product guarantees.

| Measure | Initial target |
|---|---|
| Idle average CPU | Under 0.5% over a 15-minute sample |
| Sustained CPU while idle | No busy-spin or sustained core saturation |
| Idle private working set | Target under 150 MB after warm-up; review if exceeded |
| UI response | No synchronous waits on native work or background services |
| Long-run stability | 72-hour soak without hang, orphaned tray icon or unbounded growth |
| Concurrency | At most one optimization run active |
| Shutdown | Clean exit within a bounded timeout after cancellable work stops |
| Handle/resource lifecycle | No monotonic growth in handles, GDI objects or timers during soak |

Do not optimise against a single RAM-number screenshot. Capture CPU, private bytes, handles, UI responsiveness, page faults and user-visible latency.

## 4. Diagnostics

- Local structured rolling logs.
- Default log level: Information; detailed native traces opt-in.
- Record operation ID, duration, status and native error code.
- Do not collect telemetry by default.
- Do not upload logs automatically.
- Diagnostic export is user-initiated.
- Scrub usernames, profile paths, machine names and process lists unless the user explicitly chooses to include them.
- Include OS build, app version, architecture and relevant feature-detection results.
- Never log credentials, tokens or signing material.

## 5. Security

- App runs unelevated by default.
- Elevation only for an explicitly selected operation that requires it.
- No persistent service in v1.
- Validate all IPC input if a broker is added.
- Named pipe ACL must restrict access to the current user and expected integrity boundary.
- No arbitrary command execution in broker.
- No dynamic code loading from untrusted sources.
- Verify update package signatures.
- Keep secrets/certificates out of source control.
- Use dependency scanning and secret scanning.
- Pin GitHub Actions to immutable commit SHAs for production workflows.
- Keep an SBOM for release artifacts.
- Publish source corresponding to every distributed GPL-derived binary.

## 6. CI/CD

### Pull request pipeline

- Restore and build on Windows runner.
- Format/analyzer checks.
- Unit tests.
- Dependency vulnerability scan.
- Package validation.
- Upload unsigned CI artifact for internal testing only.

### Release pipeline

1. Tag a reviewed commit.
2. Build release configuration from clean checkout.
3. Run unit and required integration gates.
4. Produce MSIX package(s).
5. Sign using protected release credentials/service.
6. Verify signature and package identity.
7. Generate checksums and SBOM.
8. Attach source archive and release notes.
9. Publish GitHub release.
10. Submit WinGet manifest only after the stable installer/update path is proven.

GitHub-hosted Windows runners are useful for builds. Native integration and UI testing must run on Windows 11 environments that actually match the supported OS matrix; do not assume a Windows Server build runner is equivalent to Windows 11.

## 7. Packaging strategy

Primary: signed MSIX.

Preferred distribution options:
- Microsoft Store, if accepted and the publisher requirements are met.
- App Installer feed for MSIX updates.
- WinGet manifest referencing the signed release package.

A portable ZIP can be considered later, but WinUI 3 unpackaged deployment introduces Windows App SDK runtime/deployment considerations. Do not promise “portable” until clean-machine installation, runtime dependencies, updates and data persistence are tested.

Use a trusted code-signing certificate or an appropriate Store signing route. A self-signed certificate is not a frictionless public-release solution.

## 8. Release gates

No public release until:

- [ ] Supported Windows 11 builds are documented.
- [ ] x64 package installs, launches, updates and uninstalls.
- [ ] Native operation matrix is documented.
- [ ] Every operation has tests and a failure result.
- [ ] No known critical deadlock or busy-spin.
- [ ] 72-hour soak passes.
- [ ] Tray icon lifecycle passes Explorer restart tests.
- [ ] No default aggressive automatic cleanup.
- [ ] Settings migration is opt-in and tested.
- [ ] GPL notices and source availability are correct.
- [ ] Package signature verifies.
- [ ] Release artifact maps to a public source commit.
- [ ] User-facing copy makes no unsupported performance claims.
