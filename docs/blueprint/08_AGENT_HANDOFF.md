# 08 — Agent/developer handoff

## Mission

Build a modern Windows 11-only successor to Igor Mundstein's Windows Memory Cleaner, with a new independent product identity, native WinUI 3 interface, and a reliable, separately testable memory engine.

The product must remain simple. Do not expand it into a general system dashboard.

## Locked decisions

- Windows 11 only.
- Faithful successor in purpose and core memory-operation capability.
- New public identity; final name TBD.
- WinUI 3 / Fluent Design.
- Windows App SDK 2.7.0 stable starting baseline.
- .NET 11 stable first choice, subject to the compatibility spike; .NET 10 LTS fallback.
- Windows 11 25H2 build 26200 minimum; validate 26H2 build 26300.
- MSIX primary distribution.
- Unelevated app by default.
- No always-running service in v1.
- No AI, telemetry, ads, unrelated features or web UI.

## First task only

Do not port all memory operations immediately.

1. Create a clean repository and record the upstream baseline commit.
2. Add licence/provenance documents.
3. Build the WinUI 3 + Windows App SDK 2.7.0 + .NET 11 compatibility spike.
4. Verify MSIX x64 build and install on Windows 11 25H2/26H2.
5. Create a minimal overview shell with mock memory data.
6. Demonstrate light/dark/system theme.
7. Prove clean app lifecycle and single-instance behaviour.
8. Report build/test evidence and any framework incompatibility.

Stop after this phase and report. Do not invent the final product name or start a broad UI redesign.

## Source reuse rules

- Original repository is the provenance anchor.
- Review the Enhanced and Community forks as research references.
- Review PRs #184, #195, #204, #212 and #203 before porting relevant code.
- Do not blindly cherry-pick PRs.
- Do not inherit the original or fork updater URLs.
- Preserve GPL-3.0 obligations and attribution.
- Record provenance for every imported file/patch.

## Engineering rules

- No blocking dispatcher calls.
- No locks across `await`.
- No UI work under a lock.
- No busy-spin loops.
- No native memory operation on the UI thread.
- One optimization at a time.
- Every native operation has a result, error mapping, privilege note and tests.
- Do not swallow unexpected exceptions.
- Do not claim a fix without a regression test and Windows runtime evidence.
- No unreviewed changes to system-wide memory operations.
- No admin requirement for the entire UI.
- No experimental SDK/runtime dependencies in production.

## Required handoff report after each phase

Include only:
1. What changed.
2. Files/projects created or modified.
3. Build/test commands and actual results.
4. Windows versions/architectures tested.
5. Known issues and blocked items.
6. Next smallest task.

Do not create unrequested documentation, agents, schedules, extra branches, generated assets or unrelated files. Keep commits focused and explain every dependency added.

## Definition of done

A phase is done only when its acceptance criteria pass and evidence is recorded. A successful compile alone is not proof of runtime reliability.
