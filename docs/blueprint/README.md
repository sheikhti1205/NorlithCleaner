# Project Lucent — Windows Memory Cleaner Modernization Blueprint

**Status:** Architecture and implementation handoff  
**Prepared:** 4 December 2026  
**Public product name:** Not chosen yet  
**Internal codename:** Project Lucent (temporary only)

This package defines a modern, Windows 11-only successor to Igor Mundstein's Windows Memory Cleaner. The intended product remains deliberately simple: show useful memory information, provide one obvious cleanup action, retain the original memory-operation capabilities, and stay reliable in the background.

It is **not** a redesign into a system dashboard, process manager, game booster, or general-purpose optimizer.

## Decisions already made

- Windows 11 only.
- Faithful successor in purpose and core capabilities.
- New, independent product identity; final name and visual brand remain open.
- Native WinUI 3 / Fluent Design interface.
- Modern C# and .NET, with native Windows APIs isolated behind a platform layer.
- Reliability, correctness, and maintainability take priority over new features.

## Recommended technical baseline (checked 4 December 2026)

| Area | Decision |
|---|---|
| UI | WinUI 3, XAML, Windows App SDK |
| Windows App SDK | 2.7.0 stable as the starting baseline |
| .NET | .NET 11 stable as the first-choice target, subject to a package/toolchain proof-of-concept |
| Fallback | .NET 10 LTS if a required stable WinUI/package dependency cannot support .NET 11 |
| Language | C# 15 when using .NET 11; avoid preview language/runtime features |
| OS baseline | Windows 11 25H2 (build 26200) minimum; validate 26H2 (build 26300) |
| Architectures | x64 first; ARM64 after native interop and packaging validation |
| Packaging | MSIX primary; portable ZIP is a later optional channel |
| Tests | xUnit for core logic; Windows 11 integration and UI smoke tests |

Microsoft lists Windows App SDK 2.7.0 as the latest stable release as of 2 December 2026. .NET 11 was released on 10 November 2026 and is STS; .NET 10 remains LTS. Both currently have a listed end-of-support date of 14 November 2028. See [References](09_REFERENCES.md).

The Windows 11 Home/Pro lifecycle table lists 25H2 and 26H2 as supported consumer releases; 24H2 Home/Pro support ended in October 2026. This blueprint therefore sets 25H2 as the initial minimum rather than claiming support for every historical Windows 11 build.

## Read in this order

1. [Product and platform decisions](01_DECISIONS.md)
2. [Technical architecture](02_ARCHITECTURE.md)
3. [Memory engine specification](03_MEMORY_ENGINE.md)
4. [Original-source audit and migration map](04_SOURCE_AUDIT.md)
5. [UI and interaction specification](05_UI_SPEC.md)
6. [Implementation roadmap and backlog](06_ROADMAP_BACKLOG.md)
7. [Quality, security, packaging and release](07_QUALITY_RELEASE.md)
8. [Agent/developer handoff rules](08_AGENT_HANDOFF.md)
9. [Official and project references](09_REFERENCES.md)

## Important scope boundary

This is a source-informed engineering blueprint, not a completed port or a claim that any fix has passed runtime testing. Findings in the source audit were identified by inspecting repository files, issues and proposed changes. The new application must still be built, tested and stress-tested on real Windows 11 environments before release.

## Naming

“Project Lucent” is an internal codename used only to organise this handoff. Do not use it as the public product name, package identity, executable name, icon text, or permanent namespace without a separate naming decision. The new product must have its own identity while preserving required upstream attribution and GPL-3.0 notices.
