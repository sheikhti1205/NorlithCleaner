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

_None yet._ No patch from upstream or from the repositories above has been applied.

| Local commit | Source | What was taken |
|---|---|---|

## Ported code, with the corrections made to it

The memory operations are ported from upstream rather than reimplemented, because they are
a set of undocumented `NtSetSystemInformation` calls whose exact arguments are the product.
The port is in `src/NorlithCleaner.Platform/Memory/WindowsMemoryOperationExecutor.cs` and
the interop it uses, first committed in `4ef0aa9`.

Two defects in the upstream code were corrected rather than copied:

| Local commit | Source file at pinned commit | What was corrected |
|---|---|---|
| `4ef0aa9` | `src/Service/ComputerService.cs` | `NtSetSystemInformation` returns an `NTSTATUS`. Upstream read the thread's last Win32 error after the call, so a failure reported whatever unrelated call had failed before it. The returned status is used and surfaced as a code |
| `4ef0aa9` | `src/Service/ComputerService.cs` | When a privilege is not held, `AdjustTokenPrivileges` succeeds for the call and reports `ERROR_NOT_ALL_ASSIGNED` in the last error. That case is treated as a failure of the privilege, so it is not reported later as a permission error from the memory call that followed |

Nine differences from upstream are deliberate. Two are declarations written the way this
port reads them, one opens the volume with a different flag, one leaves out two calls that do
nothing, one leaves out the step upstream runs on its own process after a run, one leaves out
the checks for Windows versions older than this program supports, two are behaviour it checks
or reports differently, and one is the order the operations run in:

| Local commit | Source file at pinned commit | What differs, and why |
|---|---|---|
| `4ef0aa9` | `src/Service/ComputerService.cs` | The upstream `SYSTEM_FILECACHE_INFORMATION` declares all nine fields as 8 bytes, packed to 1, which makes the buffer 72 bytes. In the structure the kernel documents, the page fault count is 4 bytes and sits in padding that the next field's alignment needs anyway, so widening it alone moves nothing; `TransitionRePurposeCount` and `Flags` are 4 bytes each, and widening those adds 4 bytes apiece. The result is 8 bytes longer than the class's 64. Both lengths are accepted; this one is declared at its real field widths so the length passed is the exact one |
| `4ef0aa9` | `src/Service/ComputerService.cs` | The volume handle is opened without `FILE_FLAG_NO_BUFFERING`. The only call made on it is `FlushFileBuffers`, which takes a handle and no buffer, so a buffering mode changes nothing about it |
| `4ef0aa9` | `src/Service/ComputerService.cs` | `MEMORY_COMBINE_INFORMATION_EX.Flags` is declared as a 32-bit field rather than 64-bit. The structure is 24 bytes on x64 as the kernel takes it, the field is never set, and declaring it at the kernel's width keeps the structure's size exact |
| `fa3dd1a` | `src/Service/ComputerService.cs` | Upstream sends two control codes to the volume handle before flushing it, and ignores both results. Its constants are decimal `589828` and `589832`, which are `0x00090004` and `0x00090008`: the first is `FSCTL_REQUEST_OPLOCK_LEVEL_2`, an opportunistic-lock request, and the second is the next code in that group. Upstream's own comments name them `FSCTL_DISCARD_VOLUME_CACHE` and `FSCTL_RESET_WRITE_ORDER`, which are not operations the headers define. A level-2 oplock request fails on a handle opened for synchronous I/O, which is how both programs open the volume, so the call cannot be doing anything. The port makes the documented call, `FlushFileBuffers`, and checks its result instead |
| `4ef0aa9` | `src/Service/ComputerService.cs` | Upstream reports volume failures three ways this port does not. It aborts the whole modified-file-cache operation at the first volume whose flush fails; it drops a volume it cannot open without a word; and with no fixed volume at all it reports success. The port flushes every fixed volume, names every one it could not open or flush in one failure, and reports an operation that found no fixed volume instead of claiming it did the work. A drive name whose remaining text is not two characters is skipped rather than turned into an invalid volume path; `DriveInfo.GetDrives` only returns lettered volumes, so that guard has not been seen to fire |
| `4ef0aa9` | `src/Service/ComputerService.cs` | Upstream's working-set operation switches to `EmptyWorkingSet` per process, with `SeDebugPrivilege`, when its legacy exclusion list is not empty; with no list it makes the system-wide call. The exclusion list is a Windows Memory Cleaner setting this program has no equivalent for, so the port always makes the system-wide call. The import says the list is not carried over; this is the behaviour that follows from that |
| `4ef0aa9` | `src/Service/ComputerService.cs` | Upstream ends every run with a "Garbage Collector" step: two forced full collections, then `EmptyWorkingSet` on its own process (`App.ReleaseMemory`, `src/App.xaml.cs`). The port does not run it. It trims the program's own working set and releases nothing held by any other process, and the report is about the machine's memory; a program that empties its own working set also pages its own code back in at the next interaction |
| `4ef0aa9` | `src/Service/ComputerService.cs` | Upstream checks the running Windows version before each area and refuses an area the system does not support. This port requires Windows 11, build 22000 or later, where all eight operations exist, so a guard could never fire and none is carried over |
| `4ef0aa9` | `src/Service/ComputerService.cs` | Upstream runs the working set first and the modified file cache last. The port runs the standby list first, because it is the default selection and the cheapest, and the system file cache last, because resizing the cache after everything else has released pages is the order that shows the result. Each operation is independent, and the report is per operation, so the order changes nothing about what runs or what is reported |

## Imported files

_None yet._ No source file from upstream is copied verbatim; the operation code is a port
with the corrections above.

| Local file | Source file at pinned commit | Notes |
|---|---|---|

