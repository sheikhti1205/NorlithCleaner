# Provenance

Every file and patch in this repository that came from elsewhere is recorded here.
If a file is not listed, it was written for this project.

## Upstream anchor

| | |
|---|---|
| Repository | https://github.com/IgorMundstein/WinMemoryCleaner |
| Commit pinned for review | `a19f25719c9b9a58a0acea99cb8adb4737d2d318` |
| Commit date | 2025-12-19 |
| Licence | GPL-3.0 |
| Relationship | Source of the memory operations and the product's purpose |

The upstream project is the provenance anchor for everything derived here. It is read
at the pinned commit above. A change to upstream after that date does not affect this
repository unless it is deliberately ported and recorded below.

## Read for reference only

These were read while auditing the original. Nothing has been copied from them.

| Repository | Why |
|---|---|
| https://github.com/Pulok-Akibuzzaman/WinMemoryCleanerEnhanced | Alternative fixes; its repository constants still point at upstream |
| https://github.com/shabhui/WinMemoryCleaner-Community | Broader monitoring utility; scope not adopted |

## Upstream issues and pull requests reviewed

| Reference | Topic | Use |
|---|---|---|
| Issue #183 | Intermittent freezing, unresponsive UI | Failure mode to avoid |
| Issue #190 | App hangs frequently | Failure mode to avoid |
| Issue #192 | Unstable after long run | Long-run test case |
| Issue #211 | Stuck on Optimize | Deadlock test case |
| PR #184 | GUI responsiveness and window state | Research only |
| PR #195 | Resource and concurrency safety | Research only |
| PR #204 | Tray notification deadlock and monitor busy-spin | Research only |
| PR #212 | UI thread blocking and deadlocks | Research only |
| PR #203 | .NET modernization proposal | Research only |

No patch from these has been applied. If one is ported later, the ported commit, the
source patch and the local commit land in the table below before the port is merged.

## Ported patches

_None yet._

| Local commit | Source | What was taken |
|---|---|---|

## Imported files

_None yet._

| Local file | Source file at pinned commit | Notes |
|---|---|---|
