# 06 — Implementation roadmap and backlog

## Delivery strategy

Build a vertical slice first. Do not create a large empty architecture and then attempt to port every native operation at once.

## Phase 0 — Repository and provenance

**Deliverables**
- New repository and new product identity placeholders.
- GPL-3.0 licence/provenance plan.
- Source inventory and upstream baseline commit.
- Branch protection and CI skeleton.
- No inherited updater, signing identity or release URL.

**Acceptance**
- Every imported source file has provenance.
- Package/app identity does not collide with upstream.
- Licence notices are preserved.
- No binary release is produced yet.

## Phase 1 — WinUI 3 compatibility spike

**Deliverables**
- Minimal packaged WinUI 3 window.
- Current Windows App SDK stable package.
- .NET 11 build proof; .NET 10 fallback recorded if necessary.
- Theme switching and basic navigation.
- Single-instance activation.
- MSIX x64 build.

**Acceptance**
- Builds reproducibly on a clean Windows build runner.
- Installs and launches on Windows 11 25H2 and 26H2.
- No experimental packages or APIs.
- Window closes and shuts down cleanly.

## Phase 2 — UI shell and settings

**Deliverables**
- Overview, Cleanup and Settings pages.
- New visual identity placeholder (not final public name).
- Versioned JSON settings.
- Settings validation and atomic writes.
- Optional legacy settings import preview.

**Acceptance**
- No memory operations are invoked yet.
- App remains responsive while mock monitoring data updates.
- Settings survive restart and invalid settings recover safely.

## Phase 3 — Memory monitoring

**Deliverables**
- Documented physical-memory provider.
- Immutable snapshots.
- Cancellation-aware polling.
- Bounded UI update path.
- Clear metric definitions.

**Acceptance**
- Metrics match Windows system tools within documented tolerances.
- No double counting.
- Monitoring can run for 24 hours without thread/timer growth.
- Idle CPU stays within the provisional performance budget.

## Phase 4 — Operation adapters

Implement one operation at a time, in this order:

1. Low-priority standby list.
2. Full standby list (advanced).
3. Working-set operation (protected/exclusion-aware).
4. Modified page list.
5. Combined page list.
6. Registry cache.
7. Modified file cache.
8. System file cache.

This order is a proposed risk-based sequence, not a claim about relative benefit. Reorder if source/API validation shows a safer dependency.

**Acceptance for every operation**
- OS/build support detection.
- Correct native signature and structure size.
- Privilege requirements documented.
- Native status/error conversion correct.
- Resource disposal verified.
- Unit tests against mocked native adapter.
- Windows 11 integration test.
- Side effects and user-facing explanation written.
- Failure does not strand the coordinator or UI.

## Phase 5 — Orchestration and automation

**Deliverables**
- Single-flight optimization coordinator.
- Progress/results model.
- Cancellation between native calls.
- Before/after memory snapshots.
- Conservative profile.
- Optional threshold automation, disabled by default.
- Cooldown and hysteresis.

**Acceptance**
- Simultaneous manual/automatic/keyboard requests cannot overlap.
- A failed operation does not prevent later cleanup or shutdown.
- No busy-spin while an operation is active.
- Auto-cleaning does not oscillate around a threshold.

## Phase 6 — Tray and Windows integration

**Deliverables**
- Shell_NotifyIcon adapter.
- Explorer restart recovery.
- Close-to-tray setting.
- Start-with-Windows setting using supported packaged startup mechanism.
- Optional Windows notifications.

**Acceptance**
- Tray icon is never duplicated or orphaned.
- App can exit cleanly from tray.
- Explorer restart restores the icon.
- Tray updates cannot deadlock the UI.

## Phase 7 — Hardening and release

**Deliverables**
- 72-hour soak test.
- Windows 11 OS/architecture matrix.
- MSIX signing and installation path.
- Release notes, licence notices, privacy statement.
- WinGet manifest after stable release process is proven.
- Portable ZIP only if its maintenance cost is justified.

**Acceptance**
- All release gates in `07_QUALITY_RELEASE.md` pass.
- Signed artifacts are verifiable.
- Source and release binary correspond to the same commit.
- Rollback/recovery procedure is documented.

## Backlog — first engineering tickets

| ID | Priority | Task |
|---|---|---|
| PL-001 | P0 | Capture upstream commit and source provenance |
| PL-002 | P0 | Verify GPL-3.0 notices and new identity strategy |
| PL-003 | P0 | Build WinUI 3 + Windows App SDK 2.7 + .NET 11 spike |
| PL-004 | P0 | Verify MSIX packaging on Windows 11 25H2/26H2 |
| PL-005 | P0 | Establish Windows 11 CI build |
| PL-006 | P0 | Implement app lifecycle and single-instance handling |
| PL-007 | P1 | Implement versioned settings storage |
| PL-008 | P1 | Implement memory snapshot provider |
| PL-009 | P1 | Add memory metric correctness tests |
| PL-010 | P1 | Implement single-flight optimization coordinator |
| PL-011 | P1 | Port low-priority standby-list operation behind adapter |
| PL-012 | P1 | Add native API error/result model |
| PL-013 | P1 | Add deadlock/busy-spin regression tests |
| PL-014 | P2 | Implement working-set adapter with safeguards |
| PL-015 | P2 | Implement remaining legacy operation adapters |
| PL-016 | P2 | Implement tray adapter and Explorer restart handling |
| PL-017 | P2 | Implement user-approved legacy settings import |
| PL-018 | P2 | Add diagnostics export with privacy scrubbing |
| PL-019 | P2 | Add 24/72-hour soak-test harness |
| PL-020 | P3 | Finalise brand, icon and installer presentation |
| PL-021 | P3 | Sign and publish first public beta |
