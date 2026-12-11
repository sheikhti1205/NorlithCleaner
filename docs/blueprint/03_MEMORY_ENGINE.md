# 03 — Memory engine specification

## 1. Principle

The engine must preserve the original application's meaningful memory-maintenance capabilities while making their effects explicit and safer.

A lower “used RAM” figure is not proof of better performance. Windows uses spare memory for cache and standby pages and can reclaim much of it when needed. Cleanup may cause later disk I/O, page faults, or application reloads.

The product must not promise permanent free memory or automatic speed improvements.

## 2. Metrics

### Required summary metrics

- Installed physical memory.
- In-use physical memory.
- Available physical memory.
- Commit charge and commit limit (clearly labelled as virtual-memory commit, not physical RAM).
- Sampling timestamp and data freshness.

### Optional detail metrics

- Standby/cache breakdown, only where the source is reliable and validated.
- Modified pages.
- System cache.
- Memory pressure indicator.

Use documented APIs first, such as `GlobalMemoryStatusEx` and `GetPerformanceInfo`. Any use of `NtQuerySystemInformation` or other undocumented/native information classes must be isolated, documented, guarded by OS/build checks, and covered by Windows-version tests.

Avoid double-counting: “Available” may already include reclaimable standby memory. Do not add standby memory to available memory in the UI unless the exact source semantics prove that the values are disjoint.

## 3. Legacy operation inventory

The original code exposes the following operation families. This is an audit inventory, not a statement that every operation should be selected by default.

| Legacy operation | New engine adapter | Risk / review focus |
|---|---|---|
| Combined page list | `CombinedPageListOperation` | Confirm support and privilege on each target build |
| Modified file cache | `ModifiedFileCacheOperation` | Volume handles, flush behaviour, I/O latency |
| Modified page list | `ModifiedPageListOperation` | Can force writeback; measure I/O side effects |
| Registry cache | `RegistryCacheOperation` | Native API semantics and support checks |
| Standby list | `StandbyListOperation` | Broad cache eviction; may increase later I/O |
| Low-priority standby list | `LowPriorityStandbyListOperation` | Narrower than full standby purge; still not a performance guarantee |
| System file cache | `SystemFileCacheOperation` | Aggressive cache changes; keep advanced/opt-in |
| Working sets | `WorkingSetOperation` | Can make applications fault/reload pages; protect critical processes |

Preserve operation granularity. Do not silently map several legacy options to one “clean” action.

## 4. Profiles and defaults

Recommended initial UX:

- **Conservative**: only the least disruptive supported operation(s), with explanatory copy. Proposed initial selection: low-priority standby-list operation only, subject to validation on Windows 11.
- **Custom**: user chooses individual operations.
- **Advanced**: exposes high-impact operations with warnings.

Default automatic optimization: **off**.

Do not automatically enable system-wide working-set trimming, full standby-list purge, or system-file-cache flushing.

The main screen can still have one prominent Optimize button. It invokes the currently selected profile and displays the actual operations being run.

## 5. Automatic optimization

If automation is enabled by the user:

- Threshold wording must be explicit: “Run when available physical memory falls below X%”, not ambiguous “RAM usage”.
- Add a cooldown.
- Add hysteresis (separate trigger and recovery thresholds).
- Do not repeat while an optimization is running.
- Do not run immediately after resume without a fresh sample.
- Require a stable low-memory condition across multiple samples.
- Never auto-run advanced/high-impact operations by default.
- Record why an automatic run was triggered.
- Make automation easy to disable.

The original source compares free physical-memory percentage with the configured threshold. Preserve the meaning only if the new UI clearly labels it; do not relabel a free-memory threshold as used-memory percentage.

## 6. Working-set safeguards

The legacy working-set operation may enumerate processes and call `EmptyWorkingSet`.

Before reusing or porting it:

- Exclude the new application itself.
- Exclude critical/system/protected processes.
- Handle access denied and process-exited races normally.
- Dispose every `Process` and native handle.
- Never fail the entire run because one process cannot be opened.
- Keep a user-managed exclusion list.
- Show a clear warning that applications may need to reload memory pages.
- Consider whether system-wide trimming should be opt-in only.
- Test browsers, IDEs, games, media apps and background sync clients.
- Measure user-visible latency after trimming; do not judge success by “available RAM” alone.

## 7. Operation result contract

Every operation returns:

- Operation ID and display name.
- Started/completed timestamps.
- Status: succeeded, partially succeeded, skipped, unsupported, cancelled, failed.
- Native error code and safe diagnostic message where relevant.
- Whether elevation was required.
- Duration.
- Any per-process failure count, without exposing unnecessary process details by default.

A run returns:

- Before and after memory snapshots.
- Per-operation results.
- Total duration.
- Cancellation status.
- A plain-language summary.

Do not report “freed X GB” unless the measurement method proves that the number represents memory made available by the operation and not merely a change in cache/working-set accounting. Prefer “Available memory changed from X to Y during this run.”

## 8. Native API policy

- Prefer documented Win32 APIs.
- Isolate undocumented NT APIs behind one adapter per operation.
- Define P/Invoke signatures and structures with explicit layout and architecture assumptions.
- Validate structure sizes on x64 and ARM64.
- Check NTSTATUS correctly; do not assume `Marshal.GetLastWin32Error()` represents an NTSTATUS failure.
- Use `RtlNtStatusToDosError` where conversion is appropriate.
- Do not silently swallow errors. Expected access-denied/process-exited cases may be classified; unexpected failures must be logged.
- Feature-detect support rather than relying solely on OS version strings.
- Never run an undocumented API from the UI thread.

## 9. Performance and safety expectations

- One system-wide optimization at a time.
- No overlapping timer/manual/keyboard-triggered runs.
- No aggressive automatic cleanup by default.
- No forced process termination.
- No file deletion, registry cleaning, driver changes, or service disabling.
- No persistent elevated service in v1.
- Every operation can be individually disabled.
- User can cancel between operations.
- Before/after values are observations, not a performance guarantee.
