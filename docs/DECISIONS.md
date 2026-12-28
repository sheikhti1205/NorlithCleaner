# Decisions

This file records what the program does and why, where the reason is not obvious from the
code. Where a sentence here disagrees with the code, the code is right and the sentence is a
defect.

## Where this differs from the starting plan

| Topic | The plan said | What this project does | Why |
|---|---|---|---|
| Name | Public name TBD; "Project Lucent" as a codename | **Norlith Cleaner** | Chosen by the project owner |
| Stack | WinUI 3 and .NET 11 | **Rust**, Direct2D with DirectComposition, DirectWrite | A cleaner's core is hand-declared native calls that run elevated. Rust checks the structure layout, buffer length and lifetime at compile time, and ships no runtime |
| Elevation | App runs unelevated; elevate per operation; optional broker process | **Whole app elevates once at launch** (`requireAdministrator`) | Reading RAM and watching the tray need no rights; every memory operation does. One prompt at launch beats one per operation |
| Elevated helper | Optional `MemoryCleaner.Broker` with a named pipe | **Dropped** | With one elevated process there is nothing to broker. Removes the pipe, its ACLs and the per-operation privilege matrix |
| Auto-start | Packaged startup task | **Logon scheduled task with highest privileges** | The only way to start elevated at sign-in without a UAC prompt. A `Run` registry entry cannot do it |
| Packaging | MSIX primary | **ZIP with one self-contained executable** | An unsigned MSIX cannot be installed, and asking people to trust a self-signed certificate is worse than a SmartScreen warning |
| Identity | Package publisher string TBD | Unpackaged; no package identity | Consequence of the row above |
| Distribution | Store, App Installer, WinGet | **GitHub releases only** | No Store, no signing |
| Licensing | GPL-3.0 if upstream code is reused | **GPL-3.0**, upstream code is reused | Operations are ported, not reimplemented. See `PROVENANCE.md` |
| Original repository | Provenance anchor | Provenance anchor, **no GitHub fork** | A fork pins the project to the upstream identity and issue tracker. Attribution is explicit instead |
| Branching | PR pipeline with branch protection | **Branch and pull request** | The release gates assume a reviewed commit |
| Local builds | Implied by normal development | **CI only** | Every build, test and package runs in GitHub Actions |
| Runtime testing | Windows 11 25H2 and 26H2 test machines | CI for everything provable; manual checklist before release | Hosted runners have a desktop and a shell, so the window and the window's pages can be proven there; Windows 11 itself cannot. See below |
| Windows App SDK package | The metapackage | **`Microsoft.WindowsAppSDK.WinUI`** | The metapackage carries the AI, search and widget components and their native payloads. Measured below |
| Default selection | Upstream selects several operations | **Every Low-risk operation**, which is the Conservative preset | The others change how other programs behave. A cleaning tool should not do that until it is asked. Selecting exactly what the Conservative preset holds means the first launch names its own selection instead of labelling it "Custom" |
| Supported Windows | Windows 11 25H2 build 26200 minimum | **Windows 11 build 22000 and later**, and the program refuses to start below 22000 | 22000 is the first Windows 11 release and the floor the APIs used here provide. Saying so once and leaving beats starting and failing partway through a change to the machine. On a machine too old to load the Windows App SDK at all the program cannot even show that message, because it never starts |

## Stack

The program is written in Rust: one language for the window, the rail, the probe and the
tests, in one Cargo workspace. Drawing is Direct2D, composition is DirectComposition, text is
DirectWrite, all through the `windows` crate. WinUI 3, XAML and .NET are gone from the build;
the retired .NET source tree is still tracked until the port merges.

Three reasons decided it, in order of weight.

The core of this program is a set of native calls that run elevated, and one of them,
`NtSetSystemInformation`, is undocumented and therefore hand-declared. A wrong structure size
or buffer length there is a fault in an elevated process, not a cosmetic one. Rust checks the
layout, the length and the lifetime at compile time and still lets the exact call be written
inside `unsafe`. C# checks none of it.

Nothing ships but the executable. Rust links its C runtime statically, so the download is one
small file with no .NET runtime, and the first launch extracts no runtime components to
`%TEMP%\.net`. The Rust build is one executable: 751,616 bytes (0.72 MB) at commit `6e74e12`,
measured in CI run `49983210635` (the earlier build at `c277119` measured 735,744 bytes in run
`49902163400`); the table below is kept for the retired build's comparison.

Every check in this repository is a GitHub Actions run, so a fault the compiler catches costs
seconds and the same fault costs a CI round trip or a manual test on a desktop. That makes
compile-time checking worth more here than in a project with a local debug loop.

What leaving a framework costs is worth stating once. DirectWrite covers measuring, wrapping and
trimming text, so no layout engine is lost, and the rectangles the rail uses are already
computed in its specification. UI Automation has to be provided per element instead of arriving
with a control framework, and that is the real price.

The rail meets the work-area edge through mirrored, curved shoulders. Direct2D draws
the same contour used for pointer input. A separate move bubble sits above the three
visible gauges. Settings and optional music controls sit below or move inward on short displays.

The rest of this file still describes the retired build in places. The behaviour it records —
one elevated process, a logon task, the tray, the rail's sampling — is still the design; its
sentences about XAML, .NET packaging and framework internals are replaced as the port lands.

## Measured package size

The shipped Rust build is one file: `NorlithCleaner.exe`, 751,616 bytes at commit `6e74e12`
(CI run `49983210635`), with `LICENSE` and `NOTICE` beside it in the ZIP. It needs no runtime,
unpacks nothing and extracts nothing on first launch.

The rows below record the retired WinUI build for comparison. Every row is a self-contained
`win-x64` publish, measured in CI on `windows-2025-vs2026`.
Each pair is two layouts of one commit, so the first three rows compare packaging choices
and the last two compare the shipped file with the folder it replaces.

| Commit | Layout | Files | Size |
|---|---|---|---|
| `9806d18` | Single file, `Microsoft.WindowsAppSDK` metapackage, uncompressed | 1 | 234.0 MB |
| `4385e25` | Single file, `Microsoft.WindowsAppSDK.WinUI`, uncompressed | 1 | 171.0 MB |
| `4385e25` | Folder, `Microsoft.WindowsAppSDK.WinUI` | 460 | 178.2 MB |
| `2d6e218` | Single file, `Microsoft.WindowsAppSDK.WinUI`, compressed | 1 | **70.4 MB** |
| `2d6e218` | Folder, `Microsoft.WindowsAppSDK.WinUI` | 460 | 178.5 MB |

Compression was turned on in `599eb52`, after the first three rows were measured, so those
are uncompressed sizes and the last row is not comparable with them. It is comparable with
the folder row: the same 460 files become a download of 70.4 MB.

The 63 MB difference is not this program. It is `onnxruntime.dll` (22.5 MB),
`DirectML.dll` (17.8 MB) and the rest of the machine-learning, search and widget payloads
that the metapackage references and nothing here uses. The Windows App SDK maintainers
confirm the split is supported for exactly this reason.

In the retired WinUI build, the first launch extracted the native Windows App SDK components to
a temporary folder, so "single file" described what was downloaded, not a process that never
wrote to disk. The 70.4 MB is the file on disk as CI published it; the download is whatever the
transport compresses that to. That unpacked folder measured 454 files and 160.7 MB in run
`48929304459` on `368c3c1`, which is the figure README quotes; the folder publish at the same
commit is 460 files and 178.6 MB, a different measurement.

The program runs from that unpacked copy but reports the file the user started as its own
path, so the sign-in task it registers points at the file that was downloaded, not at the
copy under `%TEMP%`. Two runs together recorded both lines: run `48942011260` printed
`program=` as the published executable, and run `48940915918` printed `base=` as the folder
under `%TEMP%\.net\NorlithCleaner`. `base=` was a temporary line and is no longer written;
`program=` stays in the summary because the logon task is compared against it.

## What CI can and cannot prove

GitHub-hosted Windows runners are Windows Server, not Windows 11, but they do have an
interactive desktop: GitHub's runner agent runs in a signed-in session, and a desktop program
started there gets a real window.

Can be proven in CI:

- Compilation and analyzers.
- Unit tests for core logic.
- Native memory operations: `NorlithCleaner.Probe operations` runs all eight once and prints
  what each returned. This is what proves the signatures, the structure sizes and the
  privilege names, because a wrong one comes back as a failure with a status rather than an
  answer. On the 2025 runner all eight completed (run 48813340169). The build fails on a
  thrown exception, a result naming another operation, or a status that means the request
  itself was wrong: `STATUS_INVALID_PARAMETER`, `STATUS_BUFFER_TOO_SMALL`,
  `STATUS_PRIVILEGE_NOT_HELD`, `ERROR_NOT_ALL_ASSIGNED` and `ERROR_NO_SUCH_PRIVILEGE`. The
  last two matter: a privilege name that does not exist arrives as a Win32 code, not an NT
  status, so without them a misspelt name would print a failure and pass the build. A refusal
  the machine explains — a volume that will not flush — is printed and left alone.
- The settings file: writing one, reading it back, and every way a bad file can be
  handled.
- The sign-in task: `tools/NorlithCleaner.Probe` creates a task with a unique name and with
  the program's own per-account name, reads each back, disables and re-enables the task,
  disables its sign-in trigger on its own and re-enables that, deletes the task and confirms
  it is gone. The trigger case matters because Task Scheduler keeps two separate enabled
  flags, and a trigger that is off never fires even though the task is on. Task Scheduler
  accepting the definition, and the program reading the definition back the way Task
  Scheduler stored it, are the two things a compiler cannot check. Unit tests against a
  scripted registration decide the rest, because a refusal and an unreadable state cannot be
  produced on demand on the runner: whether a change is needed, what the file stores after a
  refusal, and what it stores when the machine cannot be read at all.
- The window: `NorlithCleaner.Probe ui` starts the published single file, waits for a visible
  top-level window carrying the product's title, proves it answers a message, closes it with
  the message a close button sends, and requires exit code 0. It then runs the program with
  `--self-check`, which puts each page on screen and copies the window's pixels to a PNG.
  The images are attached to the run. The window check first passed on run 48829149346. The
  element render it used then was replaced by a screen capture in `258d21f`; run 48835180137
  is the first run whose attached images show the window's own frame, title bar and
  navigation.
- The window's page render is not read-only: opening Settings runs the page's own work, so
  `--self-check` writes the settings file when the sign-in task and the file disagree. Nothing
  else in that run changes a setting.
- The notification-area icon: the self-check puts the icon in the runner's real notification
  area, takes it away as an Explorer restart does, sends the message Explorer sends, and
  reports whether the icon came back. A build fails when the icon was not created, or was
  created and did not return. The message it sends comes from this process, so it proves the
  handler, not the integrity filter that lets a real broadcast from Explorer reach an elevated
  window; the filter is set when the window is created and a refusal is reported as
  `tray-setup=` in the summary rather than passed over. What is still manual is the icon's
  menu and clicks, and a restart of the Explorer process itself.
- Opening Settings on a machine with no settings file: in both directions. With a sign-in task
  registered the file is written to say yes; with the task removed and the file still saying
  yes, the same page writes no. `NorlithCleaner.Probe page-write` runs both halves and fails
  the build when either value is wrong. It proves the page is wired to the rule; that a value
  which already matches is left unwritten is the unit tests' contract. It refuses to run on a
  machine that already holds a settings file or a sign-in task, because it deletes the task and
  the file it created and somebody else's would be lost. Both halves passed on run
  `48948342906`; the first half alone passed on `48942011260`, before the second existed.
  The self-check waits for the Settings page's own read to finish before it takes the picture
  and closes the window, so a run that succeeds cannot end with that write still in flight. A
  read that does not finish inside the wait is a failed page, and the build stops there.

What the first release run proved is `48964705080`, on tag `v1.0.0-beta.1`. It is the one that
has executed the part only a tag can reach: it read the version from the tag, passed its own
gate, ran the tests, the sign-in task, all eight operations, the window and page render, the
page-write check and the unpack measurement again, then staged the single published executable
with `LICENSE` and `NOTICE`, wrote `SHA256SUMS.txt`, and published
`NorlithCleaner-1.0.0-beta.1-win-x64.zip` (64.5 MB) as a pre-release. Downloaded here, the
archive hashes to the value the release page lists and holds three entries: the executable,
`LICENSE` and `NOTICE`.

What the second release run proved is `48972147095`, on tag `v1.0.0-beta.2`, from the merge
commit `f541cd45`. Its gate read the workflow runs for that commit, which is the evidence the
first run's gate did not have, and the publish step re-read the tag before creating the
release. The run recorded `tray=added` and `tray-restart=ok` with no `tray-setup=` line, so the
integrity filter was accepted, and the probe recorded `after trigger off: RegisteredElsewhere`
and `after trigger on: Registered` for both task names, so a disabled sign-in trigger is read
as not registered. The archive is `NorlithCleaner-1.0.0-beta.2-win-x64.zip` (64.5 MB, SHA-256
`e11c3f45b47b031b3ceefd8e9df74dee157818f8f84c8bd6545019501d6875ce`), holds the same three
entries, and its hash matches `SHA256SUMS.txt` and the release page.

What the third release run proved is `48980053043`, on tag `v1.0.0-beta.3`, from the merge commit
`23e37a54`. The gate read the workflow runs for that commit and the publish step checked that the
tag fetch succeeded before it compared the tag. The unit tests totalled 120 with none failed,
including the new test that a cancelled run still refuses the call it abandoned. The self-check
again recorded `tray=added` and `tray-restart=ok` with no `tray-setup=` or `problem=` line, and the
probe recorded the trigger round trip for both task names. The archive is
`NorlithCleaner-1.0.0-beta.3-win-x64.zip` (64.5 MB, SHA-256
`977e5b281eeb9f696ba0cbaec03a1b2f4d42dd5c7d78bb1d6920ca3aeea1210a`), holds `NorlithCleaner.exe`,
`LICENSE` and `NOTICE`, and its hash matches `SHA256SUMS.txt` and the release page. The builds for
beta.2 and beta.3 differ only in the coordinator's cancellation ordering, which the product never
reaches today because its only caller passes no cancellation token.

Cannot be proven in CI:

- The icon's menu and clicks, and recovery from a real Explorer process restart.
- The sign-in task actually starting the program at sign-in, elevated and without a prompt.
- Sleep/resume behaviour.
- A 72-hour soak with a live UI.
- Anything specific to Windows 11 rather than Windows Server 2025, including the appearance
  of the backdrop on a themed desktop.

Those are a manual checklist run once against a release candidate, before the first stable
release. The window check above proves the program starts, shows a window, draws its pages
and puts its icon back after the message Explorer sends when it restarts; it does not prove
a real Explorer restart, and it does not prove the sign-in run.

The soak check in `tools/NorlithCleaner.Probe` is not that soak test. It runs the plumbing
that a long session keeps using — a memory reading, a full coordinator run with an
executor that does nothing, a report, a settings save and load — for 60 seconds and
compares threads, handles and the managed bytes still live after a full collection. It
catches growth in this program's code; it says nothing about a window that has been open
for three days.

The private bytes of the process are printed as well but not asserted. On a hosted runner
that figure is not a measure of what the program kept: 63,537 iterations in run `48800667099`
left 29 MB behind, 79,764 in run `48837867205` left 89.8 MB, and 124,590 in run `48798754443`
left 29 MB again. The runtime commits arenas faster than it returns them, so the number
follows how the machine happened to schedule the allocation, not a leak. A check that fails
when the runner gets faster is a check people learn to ignore, which is why the assertion is
the managed bytes still live after a full collection.

## Release shape

| Topic | Decision |
|---|---|
| Version | The git tag is the version: `v1.2.3` is a release, `v1.2.3-beta.1` is a pre-release. Nothing is guessed from a commit count |
| Archive | `NorlithCleaner-<version>-win-x64.zip`, containing `NorlithCleaner.exe`, `LICENSE` and `NOTICE` |
| Checksum | `SHA256SUMS.txt` is attached to the same release, because an unsigned executable that is run as administrator should be checkable |
| Trigger | Pushing the tag, on a commit that is part of `main`. The workflow reads the workflow runs for that exact commit, filtered to `ci.yml` and a `push` event: it refuses while any attempt is unfinished, refuses when an attempt has no finish time, and refuses when the newest finished attempt is not a success. A check run is not trusted for this, because a pull request's runs are reported against the pull request's head while the job builds a synthetic merge commit, and any application can write a check run with the same name |
| Tag binding | The publish step re-reads the tag from the remote and refuses if it no longer points at the commit the job tested, and `gh release create` runs with `--verify-tag` so a tag that vanished is not recreated from the default branch |
| Signing | None. No certificate is held and no signing service has been arranged. SmartScreen warns; Smart App Control can block the program where it is on. The README says both |
| Update manifest | A stable tag builds `NorlithCleaner-<version>-win-x64.manifest.json` from the exact archive and its three files, attaches it with `SHA256SUMS.txt` to a draft release, and uploads the same files as a review artifact. The private Ed25519 key stays offline: `tools/update_signature.mjs` signs the exact manifest bytes and checks the signature against the pinned SPKI public key. The `Finalize signed release` workflow accepts the base64 signature, checks the draft asset names and manifest version, verifies the signature, uploads `NorlithCleaner-<version>-win-x64.zip.sig`, and publishes the draft. Pre-releases keep their immediate pre-release publication and do not carry an update manifest |

`LICENSE` and `NOTICE` travel in the archive because GPL-3.0 requires the licence and the
attribution to accompany the binary. They are the only files besides the executable: no
installer, no configuration, no folder of runtime files.

Signing was checked, not dismissed. SignPath Foundation signs open-source projects for free,
including one with a GPL-3.0 licence and a public repository, but it requires an existing
release, a published signing policy, multi-factor authentication on every account involved,
and manual approval of each release. That is an account and a decision for the project
owner, not something a build can adopt by itself. Until it is arranged, Windows treats the
program as an unknown publisher: SmartScreen usually offers **Run anyway**, and Smart App
Control, where it is on and has no reputation for the file, can block it with no per-program
exception. The README tells a reader both, including that Smart App Control can be turned off
for the installation and turned back on afterwards.

In the retired WinUI build, first launch cost something: `IncludeAllContentForSelfExtract` was
set, which extracted the bundled Windows App SDK components and the managed assemblies to a
folder under `%TEMP%\.net` before the window appeared, and the SDK warned that this was a
compatibility mode. The runtime did not remove that folder when the program exited, and each
build got a folder of its own. The Rust build has none of this: it is one executable that
extracts nothing on first launch.

## Notification area

The tray icon ships in the first release. It is a hidden window of the program's own with
a Windows popup menu, not a XAML flyout: a popup menu takes screen coordinates directly and
the system handles the dismissal behaviour that a flyout would have to reproduce.

The hidden window is an ordinary hidden window rather than a message-only one, because
message-only windows do not receive broadcast messages, and the broadcast that matters is
Explorer announcing it has restarted. The icon is added again when that arrives.

That broadcast is sent by Explorer, which runs at medium integrity, and this program runs
elevated. Windows blocks a message sent from a lower-integrity process to a higher one, so an
elevated window does not receive the broadcast by default and the recovery would never run
where it is needed. The window allows that one message through
(`ChangeWindowMessageFilterEx` with `MSGFLT_ALLOW`) when it is created. The acceptance is
reported in the self-check; the check's own message comes from this process, so it exercises
the handler but not the filter, and that limit is stated rather than glossed over.

Closing the window keeps the program running only when the setting is on **and** the icon
is actually present. Hiding the window with no icon would leave a program that cannot be
reached.

Bringing the window back restores it first when it is minimized. Showing or activating a
minimized window leaves it minimized, which would make the icon and a second launch look
like they did nothing.

Nothing raised from the tray's window procedure is allowed to throw. An exception there
reaches nobody up the stack and ends the process, so a click that fails is recorded and
swallowed, and the icon is still there to click again.

## Starting with Windows

The sign-in task is named after the account that turns it on, as in
`Norlith Cleaner (name)`. Task Scheduler keeps one namespace for the whole machine, so a
single fixed name would let one account's "turn this off" remove another account's entry,
and would leave the Settings page of one account reporting on the other.

Turning it off only reports success when `schtasks` removed the task. A refusal is shown
instead of assumed away, because guessing would leave the toggle saying off while the program
still started at sign-in.

A query that fails is told apart from a task that is not there. Both come back as a non-zero
exit code and the message is localised, so the answer is taken from the machine instead: Task
Scheduler keeps a file for every registration under `System32\Tasks`, and the state is
reported as not registered only when that file is absent. A file that exists but cannot be
inspected is an unreadable state, not a missing one. Either way the Settings page and an
import cannot mistake an entry nobody can see for no entry and skip a change that is still
needed.

The reading the Settings page uses compares the command, the account, the run level and the
two enabled flags: the task's own, and the sign-in trigger's. A trigger disabled on its own
leaves the task enabled and still never fires, so reading only the task's flag would report an
auto-start that never happens. A task that points at the right file but would not start it
elevated is reported as not this program, rather than as a working auto-start. The account is
compared as a security identifier, because Task Scheduler stores the principal's account that
way and the logon trigger's as a name; the two are the same account written differently in one
document.

The reading is against what the task would do rather than the bytes that were written, since
Task Scheduler normalises a definition: it drops every setting that equals its default, so a
working task comes back with no `Enabled` element and only a disabled one carries `false`.

Turning the setting on writes the setting first and changes the machine after. If the machine
refuses, it is read again and the write is undone to what it reports, so the file never claims
a sign-in entry that does not exist and never keeps claiming one that was just removed. The
import path obeys the same rule, and it compares the imported choice with what the machine
reports rather than with the value already saved: the two can disagree because the task was
deleted in Task Scheduler, disabled, or left pointing at an older copy, or because the
settings file was restored from a backup. A sign-in choice that already matches changes
nothing; one that does not is applied, or stored as the machine's actual state if the machine
refuses. The selection it did import stays, because that part was saved and is what the file
says.

Both paths use one function, `SignInReconciliation`, which reads, changes, and reads again
after a refusal; its answer is the value the file then holds. An entry that points at another
copy of the program is not this copy starting at sign-in, so the file records it as off. Its
tests cover each answer: already matching, changed, unreadable before the attempt, refused
with the machine still in the old state, refused after the machine reached the wanted state
anyway, and refused with the machine no longer readable.

Opening the Settings page compares the machine with the file and writes the machine's answer
back when the two differ, so a task that was deleted, disabled or replaced outside the program
does not leave the file, or the copied diagnostics, claiming an entry that is not there. The
comparison lives in `SignInCapture` so it can be tested without a window: a match, each
direction of disagreement, an unreadable machine, and a file that cannot be written. A machine
that cannot be read writes nothing, and a write that fails leaves the file as it was and is
reported. The copied diagnostics name the file's value as saved and the machine's as what the
machine reports, so the two are never printed as one claim. The page itself is proven by the
probe, which registers a task, starts the published program with no settings file, and reads
the file afterwards; the switch shows the machine even when the file could not be written,
because the machine is what decides whether the program starts.

## Settings

The file is JSON with the operations stored by name, written to a temporary file and moved
into place, so a crash during a save leaves the old file or the new one and never half of
either. A name the program does not recognise is dropped with a warning rather than
discarding every other setting.

Every change goes through one gate in `SettingsSession`, and a change is expressed as a
function applied to the settings that are current when it runs, not as a finished copy taken
earlier. Two pages can therefore change two settings at once without the second overwriting
the first: the screens are separate, but there is one file.

A change is written before it is applied. A change that cannot be saved is reported and not
applied, so the window never shows a setting that the next launch will not have. A page that
keeps a control in a state the file does not have is a bug, and each page puts its controls
back to the stored value when a save fails. The sign-in switch is the exception, because the
machine rather than the file decides whether the program starts: the switch and the line above
it show what the machine reports, and the file follows. When the file cannot be written to
match, they still show the machine and the page says the saved setting could not be brought in
line, because showing the stale file instead would hide an entry that is really there.

The last run's report lives in the shared state rather than in the page that started it. A run
can finish while another page is on screen, or while the window is hidden in the notification
area, and the Overview page shows that result when it is next opened. Without it, the page
would look as though nothing had been run since the last time it was shown.

The interface icons are drawn from bundled vector geometry rather than a glyph font or
network download. Lucide is the default style, Tabler is the second bundled open-source set,
and Classic keeps the original hand-built icons; the style is chosen in Settings and stored
as `iconPack`. The Lucide and Tabler tables are generated from official Iconify SVG data by
the in-repo generator `tools/gen_icons.mjs`, which embeds the icon-name-to-Lucide/Tabler slug
mapping and fetches `https://api.iconify.design/lucide.json?icons=...` and
`https://api.iconify.design/tabler.json?icons=...`; run it from the repository root with
Node.js 18 or newer after `npm install --no-save svgpath`, and it writes
`crates/app/src/ui/icon_data.rs`. No upstream icon-set version is pinned: the Iconify
collection metadata observed on 2026-12-22 reported Lucide 2,199 icons (lastModified
1797578063) and Tabler 7,009 icons (lastModified 1797674089), and regeneration uses whatever
the API returns at that time. The generated module keeps a module-level
`clippy::approx_constant` allow because coordinates such as 0.785 and 0.707 are icon geometry
rather than mathematical constants. Their licenses are recorded in `NOTICE`, and tests check
the generated tables match the named constants in enum order and every point is finite and
normalized. Chart range, presentation and zoom state are stored per page (and per Usage
and Activity section) in the same settings file so returning to a page or restarting the app
keeps the view until it is changed or reset; invalid stored values fall back silently. The
main timeline charts on the eight dashboard pages share a persisted `chartHeightDip` height
(default 320 DIP, clamped to 278-640), resized from a bottom drag handle or 20 DIP minus/plus
buttons; drag changes preview live and save on release, button changes save immediately, and
double-clicking the handle resets to the default. Their viewports are absolute Unix-second
windows built from one shared 180-bucket plan per visible window: Following keeps the rolling
range ending at the newest reading (`Live` uses persisted `chartLiveWindowSeconds`, default
1 minute, clamped 60 seconds to 24 hours per page), while pan freezes `Inspecting` and Resume,
Ctrl+0 or double-click on the plot returns to Following. Missing buckets stay non-finite gap
markers instead of zero, and axis labels follow the visible duration rather than the range
name. Legacy fractional `chartZooms` still load without becoming a saved Live duration.
The timeline range and presentation selectors are dropdown fields rather than segmented
controls; the range dropdown offers only 1D, 1W, 1M and All (one year), and Live is a
separate button beside it that reads Live while following the live window and Go live
otherwise; clicking it switches any other range to Live or resumes a Live inspection.
Each dropdown opens a transient option list, and choosing Combo opens the Customize Combo
popup. That popup edits a draft of per-series Combo styles (Bars, Line, Area, Dots or
Dotted; single-series charts add an optional overlay), with Reset, Cancel and Apply.
Apply saves the styles and Combo presentation together as `chartComboStyles`, an array in
`Page::ALL` order whose entries are keyed by stable metric id; missing or invalid entries
fall back to the page defaults. Multi-series defaults keep the first series as Bars, the
second as Area, the third as Dotted and later series alternating Line and Dotted; a
single-series default is Bars with a Line overlay. All Combo layers share the timeline
buckets, x and y domains, and a single-series overlay shares one legend and tooltip row.
Legacy Grouped and Stacked saved presentations load as Bars.

Timeline fill has one persisted `chartFillDirection` setting (`left`, the default; `center`; or
`right`; legacy `from-left`/`from-right` values load as left/right). All modes share the fixed
selected duration width and never stretch the trace to fit. Left pins a partial recording's
start to the left edge and leaves the unfilled future blank; Center keeps the elapsed span
centred with any odd spare slot on the right; Right keeps the rolling window ending at the
newest sample so the newest stays on the right edge and the past stays blank. Once the recorded
span covers the selected duration, all modes use the same rolling window and scroll together.
`1M` follows the trailing calendar month (28-31 days) instead of a fixed 30-day count. Axis ticks
are drawn only within the recorded span, so no future time and no pre-recording time is labelled
as data. Inspected windows ignore the fill direction, and preview data keeps its generated span. A timeline series with at least one finite point is Ready, so a
single retained aggregate still renders honestly on every range instead of appearing empty.

Shift+scroll (and horizontal wheel panning) moves a timeline chart backward through every
retained reading even when the selected range fills the window, keeping the visible duration
constant and clamped to the oldest retained point. A Live chart that reaches the newest edge
again resumes following; other ranges clamp at the right edge without shrinking.

Chart axis labels and tooltips format every timestamp in the PC's local time zone (falling
back to UTC arithmetic only if the platform conversion fails). Preview data is generated
inside the selected timeline window instead of its own span, so preview charts, axis ticks
and recorded charts share the same window and timestamps.

Timeline bars in a shorter partial bucket (for example the shorter final bucket at the window
edge) narrow in proportion to the bucket's duration relative to a full bucket, instead of
keeping a full-width slot while their centre is aligned to timeline time.

The Network page chart adds a third "Total" series beside Receive and Send, summing both
directions where both were measured in the same bucket; buckets missing either direction stay
gaps instead of under-reporting. Its bucket metadata adds average, min and max the same way.

Settings is organised into six sections in this order: Appearance & display, Charts, Edge rail,
Alerts & quiet hours, Schedule and Data & maintenance. A compact jump bar of chips above the
cards scrolls to a section's card top, clamped to the page's maximum scroll, and does nothing
when that section top is already on screen; chips wrap onto another row when the width or app
text scale needs it. The Charts card holds the fill-direction tiles for `chartFillDirection`
and the same shared `chartHeightDip` control as the chart strips: minus and plus step by 20 DIP
and are disabled at the 278 and 640 DIP bounds, and Reset returns to 320 DIP and is disabled
at the default. Each fill tile shows a labelled diagram of the trace in its fixed region with
blank unfilled space on the other side; these are diagrams, not recorded readings. Tile state is
exposed as selected to accessibility tools, and every new control is in the Settings focus order.

Reading-history retention is a persisted `retentionMode` setting: `all` (the default, keeps
everything), `year`, `half-year` or `quarter`. The Data & maintenance card exposes it as a
"Keep reading history" segmented control with All, 1 year, 6 months and 3 months. Keeping
everything performs no deletion; any other choice trims stored samples and rollups older than
that window on startup and whenever settings change, then persists the result. Usage history
and cleanup receipts are separate archives with their own clear actions, so this control never
removes them. The default remains "all" until the user changes it. The Data & maintenance
storage note reports how many metrics are stored, the local date the oldest reading was
recorded, the serialized size of the stored readings, and the active "Keep reading history"
choice. When stored readings reach 64 MB the app shows a one-per-session warning dialog that
deletes nothing and offers "Open storage settings"; confirming it opens Settings at the
retention control. All chart selector lists with overflowing options draw a draggable
scrollbar wired to the same option scrolling as the keyboard and wheel.

The protected-process list is editable beyond the three quick toggles (explorer.exe,
csrss.exe, dwm.exe): every process row carries a Protect/Unprotect shield action, and
Settings > Data & maintenance has a validated executable-name field (bare `.exe` names
only, normalized lower-case) plus removable rows for saved custom names. Saved names
apply to manual cleanup, scheduled cleanup and process actions, while critical-process and
system denylist refusals remain independent.

Activity keeps its five-row cleanup summary, adds an All/Completed/Partly completed/Failed
filter and a Show all runs toggle that opens a paginated browser card (25 runs per page,
Previous/Next controls) over the same newest-first report data. Rows and the matching
Usage history cleanup log read records newest first, matching the stored order.

Process-table sorting covers only the measured columns: CPU, memory, name, PID and GPU.
No battery sort column is offered because Windows does not expose a trustworthy
per-process battery attribution through the app's power and process APIs; battery readings
remain device-wide and nothing is fabricated to fill that column.

The self-check writes a stitched full-page capture (`full-<page>.png`) for each of the 14
pages at the fixed self-check viewport: overlapping native strips are captured at clamped
scroll offsets, the sidebar/topbar/scrollbar gutter are excluded, layout height must stay
stable and overlap pixels must agree; a mismatch fails the self-check. A full-scroll layout
test sweeps every page at four offsets and checks hit regions stay finite and inside the
viewport while content height stays constant.

Visible history rows use plain metric names such as "CPU total" and "Download rate" instead
of raw dotted ids, and the Settings/About/Activity copy uses "Copy diagnostic details",
"Import previous cleanup choices" and "temporary view" rather than "legacy" or
"diagnostic build" jargon.

Before a different program version opens the local stores, every existing profile file
(settings.json, history.json, usage.json, activity.txt) is copied byte-for-byte into
`backups/pre-<version>/` (or `from-<old>` when a previous marker exists) and verified, with
a `.profile-version` marker written only after the copy succeeds. A failed backup stops
startup with a message rather than letting a new version overwrite older data; no backup is
deleted automatically.

Update checks (`core::update` + `platform::update`) read the official GitHub latest-release
feed over HTTPS with no token, installation id, version or profile data and never install
anything. Versions compare numerically as `vMAJOR.MINOR.PATCH`; drafts, prereleases,
malformed or downgrade/equal versions and releases without the exact
`NorlithCleaner-<version>-win-x64.zip` asset with an HTTPS link are rejected with a stated
reason. The response is bounded to 512 KiB and release notes to 4,000 characters. About has
an Updates card with "Check for updates" (background worker, disabled while checking) and
"View releases" (manual fallback via the shell). Results show the installed version,
the candidate version and archive, or the concrete failure; authenticated update manifest
support now verifies detached Ed25519 signatures (`core::ed25519`, RFC 8032 vectors) over
the exact manifest bytes with a pinned key decoded from Ed25519 SPKI PEM, and accepts only
the `norlith-cleaner` stable x64 schema naming the exact archive and the three root files
(`NorlithCleaner.exe`, `LICENSE`, `NOTICE`) with positive sizes, 64-hex SHA-256 digests,
bounded totals, no duplicates or path names, and a strictly newer version; manifest and
signature asset names are fixed beside the archive. The crash-recovery
update journal (`core::update_journal`) records old/new version, old/new EXE+LICENSE+NOTICE
hashes, archive hash, profile generations and a strict phase (`prepared`, `swapped`,
`committed`, `rolled-back`, `needs-manual`) with validated transitions and a startup
recovery action (remove staging, restore old, finish commit, clean temporary, stop manual);
`platform::update_journal` stores one fixed `update-journal.json` in the update folder via
flushed, read-back-verified sibling temporary bytes and `MoveFileExW`, refuses to overwrite
a damaged journal and leaves it unchanged for manual recovery. The release feed now
requires the archive, signed manifest and detached 64-byte signature assets together with
exact official GitHub release URLs and bounded sizes; the manifest archive/files are
checked by size and SHA-256 (`core::sha256`). The download path restricts redirects to
approved HTTPS GitHub release hosts, resolves redirects manually with WinHTTP redirects
disabled, fetches bounded manifest/signature bytes, verifies them before use, and streams
archives into a sibling temporary file that is flushed, hashed, verified against the
manifest and moved into place with `MoveFileExW` only after verification. Update archive
extraction (`core::archive`) is dependency-free and strict: exactly the three manifest
root files, no directories/links/reparse entries/duplicates/paths/encryption/ZIP64 or
unsupported methods, stored and bounded raw-DEFLATE (stored/fixed/dynamic) decoding, and
length+SHA-256 verification against the signed manifest before bytes are returned.
`platform::update_staging` rejects relative paths and junctions/reparse points, stages
each verified file into the fixed `staging/v<version>` folder with flushed read-back
atomic writes, hashes installed files for the journal, and writes the `Prepared` journal
last so recovery can remove staging if the transaction never advances.
`core::update_journal` also defines the strict private trial `ReadinessSignal` (schema 1,
target version, new executable SHA-256, newer profile generation, timestamp) and validates
it within the 60-second private window against a `Swapped` journal. `platform::update_swap`
verifies staged and installed file hashes, backs up old program files under the protected
`backup/v<from>-to-v<to>` folder, durably records `Swapped`, replaces and verifies new
files, writes/validates the private readiness signal and records `Committed` before
normal writes; startup recovery removes prepared staging, restores the verified old pair
and blocks repeat offers on uncommitted swaps, finishes committed cleanup, or stops with
manual instructions and the backup path when verification fails. Both the GUI startup and
headless scheduled launch run update recovery before profile backup/stores open, and
About's update check shows a rolled-back version as blocked rather than offering it
again. The protected exit-helper flow (`platform::update_helper`) copies the running
executable to the fixed protected `.NorlithCleaner-update-helper.exe` beside it after
verifying the prepared journal/old/new hashes, creates a shared `update.lock`, launches
the helper with only the fixed `--update-helper <parent-pid>` role, and asks this window
to close. The helper waits for the original process, swaps staged files via the journal,
launches the installed executable with `--update-trial`, and waits up to 60 seconds for a
trial that backs up/validates the profile and initializes the shell without normal writes
before writing the private readiness signal. The helper commits the journal on success and
starts the new normal program, or blocks the failed version, restores the old verified
pair and removes the lock on failure; normal and scheduled startups honor the lock and
clean stale helper copies. About's Updates card now offers Download update (worker thread
fetches/verifies/stages) and Install and restart (launches the helper and exits) beside
the Check for updates and View releases fallback buttons. Because the active-recorder
coordination gate (service stop/flush, dual-path journaling, trial durable point, and
restore of the prior running state) is not proven yet, in-app Download and Install stay off
while the boot recorder service is registered in any state (including stopped), when its
registration cannot be read, or when its binary path names another executable. About then
shows a Recorder maintenance button that opens Settings > Data & maintenance beside View
releases, and the install path re-checks the registration live before starting. With no
recorder registration, Install first acquires the shared lock, refuses while cleanup is
running, drains cleanup for up to 30 seconds, stops sampling timers and flushes metric and
usage history, aborting (releasing the lock and restoring sampling) on any failure, sets the
Installing state that blocks cleanup starts and scheduled cleanup while the install is
closing, and only then launches the helper. An unregistered recorder's leftover machine log
is validated read-only in the trial without starting the service. The shared `update.lock`
is honored by normal, scheduled, service, rail-render and music-probe launches, the helper
claims the lock with its own live pid before the parent exits, and a lock whose recorded
pid has exited is cleared at startup or when a new install acquires it.

Damaged or newer local data files are protected from silent replacement: when
`history.json`, `usage.json` or `activity.txt` cannot be read/parsed or reports an
unsupported version/format (or activity rows were malformed), the store keeps the original
file bytes untouched and enters read-only recovery. Autosave, flush, clear and activity
push return an explicit read-only message instead of writing an empty replacement, so a
later version's data or a damaged file can be recovered or downgraded safely. The same
guard applies to `settings.json`: a newer format version (or negative version), invalid
JSON or unreadable file falls back to defaults with a warning and refuses saves with the
read-only message until a clean load succeeds, leaving the original bytes untouched.

The Light theme now separates outer groups from inset rows the same way Dark and AMOLED
already did: `card` is a soft group tint (`#E9EEF5`), `card_alt` is white for rows, fields
and secondary buttons, `card_hover` is a light hover tint, and borders are adjusted to keep
the contrast checks passing. The secondary palette mirrors these roles so shell, widgets and
pages agree.

Settings replaces the wrapping jump-chip bar with a pinned dropdown section picker that
shows one selected section at a time (Appearance by default). The Settings column is capped
at 880 DIP on wide windows. Layout moves only the selected
section directly below the picker and sizes the scrollable content to that card; unselected
sections are neither drawn nor hit-tested, and their controls are excluded from focus order
and accessibility nodes. The picker menu lists all six full section names with the current
selection; choosing one saves the current section's scroll offset, restores the target
section's remembered offset clamped to its content, closes menus and restores focus to the
picker. Search results that target a Settings row select the owning section before
calculating the row's scroll offset and focus, update the target section's remembered
offset, and Settings captures prepare the relevant section explicitly. Self-check captures
include the Data & maintenance section as well as Appearance, Charts, Rail, Alerts and
Schedule. The Settings heading, active alert card and section picker stay pinned
at the top of the viewport while only the selected section body scrolls underneath a clip;
pinned hit regions ignore the scroll offset, body hits are clipped below the pinned band,
and row scroll calculations account for the pinned height. Full-scroll Settings captures
stitch only the scrolling body strips below the pinned band so fixed chrome is not compared
twice.

Shared control primitives now define the group/row hierarchy: `RADIUS_ROW` (16 DIP) sits
between control (12) and group-card (24) radii, `Canvas::nested_row` paints a row surface
with hover tint and optional focus ring, and segmented controls draw true capsule tracks and
pills derived from their height. Settings toggle/adjust/accent/custom-protected rows, Cleanup
operation rows, and Schedule toggle/upcoming rows now use the shared nested row surface.
Activity's scheduled-cleanup list rows and dialog detail blocks also use the shared nested
row surface, keeping detail paths and receipts grouped inside the modal's body. Shared
data-chart List/Bars rows (used by Usage history and Activity) use inset nested-row surfaces
with a four-DIP gap between rows, horizontal content padding and no per-row divider line, so
every data list follows the same group/row hierarchy. Selectable tiles and cells use the
shared `Canvas::choice_tile` primitive (alternate surface, hover tint, accent-soft selected
fill with accent outline and optional focus ring); Settings chart-fill and rail-theme tiles
plus Usage history calendar day cells now share that primitive. Segmented selectors use
`Canvas::segment_choice` for selected/hovered segments over their shared track, and process
table hover/selection rows use `choice_tile` so table highlighting matches other selectable
surfaces. Text inputs (Settings rail accent and protected-name fields, Usage history search,
Schedule name field) share `Canvas::field_surface` for fill/hover/active outlines, and
Schedule calendar day cells use `choice_tile` with the today outline layered on top.
Shared composition/history bar rows now use inset nested-row surfaces with horizontal text
padding, and inset preview/diagram panels use `Canvas::inset_panel` (card fill + soft
border); Settings rail previews and chart diagrams use the shared field/inset surfaces.
Settings rail-item editor rows and the chart-height row use nested-row surfaces, and the
shared process-table search field uses `field_surface`.

Overview summary cards now lead with Memory available (with a "used of total" detail
when both readings are available), followed by CPU, Disk activity, Network download
(with an Upload detail when available), GPU, NPU and Battery (with the charging state
when available). The seven destinations and navigation behaviour are unchanged. Its top
process list is sorted by memory with CPU as the secondary column; process selection,
protection lookup and frozen ordering use the current page's process list rather than
always the CPU leaders.
Overview trends now stack two plots over one shared range/presentation control row and one
shared chart-height strip: System activity (CPU bars with disk activity line, 0-100%) and
Network traffic (Download bars with Upload line, one speed axis). Both plots are built from
one combined 180-bucket plan and the same inspected window, hover/keyboard inspection,
pan/zoom and bucket drill-down; Combo defaults are keyed per plot metric (Bars/Line for
both plots), and each plot keeps its own empty/unavailable state instead of borrowing the
other's error. `chart_plot_at`, resize focus scrolling and bar-bucket lookup check both
plots.

The CPU page now reads CPU usage, then processes using CPU (Now, with search/sort/actions),
then individual cores last, so the long per-core grid cannot push the process list below a
scroll tail; the page height is measured from the core section and its layout tests assert
the new order.

The Memory page now leads with one "Memory now" capacity panel instead of four summary tiles
and a separate composition card: In use and Available figures in equal columns (stacked on
very narrow widths), a blue/teal used/available strip and ratio only when total/used/available
form a consistent split, the local Updated time, and four nested detail rows (Cached,
Committed / limit, System memory paged and nonpaged) with missing values reading "No reading"
or one honest message when no details exist. Memory history follows, then top processes by
memory.

The Network page now leads with one "Network now" panel instead of four summary tiles: Total,
Download and Upload rates in three equal columns (stacked below 340 DIP inner width), Total
shown only when both directions are available from the same sample (otherwise "No total"),
and one nested Received / Sent transferred-bytes row; local Updated time; then the transfer
chart and adapter list.

The Storage page now leads with one "Storage now" activity panel (Busy now, Reading and
Writing in three equal columns, stacked below 340 DIP inner width, local Updated time), then
one Drives panel with one nested row per physical disk (or logical drive fallback): title and
model/kind, volume capacity/free/used detail or honest "space not reported"/"No drive letter
reported", health and temperature (with not-reported fallbacks), and Busy value; one honest
message row when no drives exist. The disk-activity chart follows the drives.

The NPU page now leads with one Activity panel instead of three summary tiles: local Updated
time, "Activity now" with the reported model (or an honest no-NPU explanation), and a large
current percentage showing exact 0%, <1% for positive sub-1% readings, or No reading; then
the utilization chart, NPU memory rows, and device details last. Memory and device tests
were updated for the new order and activity value formatting.

The GPU & devices page now leads with one "GPU now" panel instead of four summary tiles:
two equal inset panels (stacked below 460 DIP inner width) for GPU activity (large percent
with 0%/<1%/No reading handling, mauve meter, busiest task note) and Graphics memory (large
bytes used, "of budget available · percent" note or budget-unavailable note, blue meter
clamped when over budget), with local Updated time; the activity chart, engines, adapters
and top processes follow.

The Battery page now leads with one "Battery now" panel instead of four summary tiles: local
Updated time, charge value with 0%/<1%/No reading handling, AC/charging status line (honest
unavailable fallback), estimated remaining or Windows-estimate fallback (otherwise Time
remaining unavailable), mint charge meter, then the charge chart; Battery details uses
nested label/value rows with no empty tracks for non-percentage fields and omits the
duplicate Charge row.

The CPU page now leads with one "CPU now" panel instead of four summary tiles: local Updated
time, large total percentage with 0%/<1%/No reading handling, System and Programs part
readings (labelled as parts of the total, with "unavailable" fallback), and a blue activity
meter; the chart, top processes and per-core cards follow. Max core stays in the per-core
section rather than the summary.

Settings omits the alert banner entirely when there are no active health alerts, moving the
section picker and cards up; the banner appears again with the live count and
Acknowledge alerts action when an issue is active. The clear metric-history, usage-history
and activity-runs confirmations state that exported files and local profile backups remain
after the clear.

The optional boot recorder's machine log format is implemented (`platform::machine_log`):
a versioned tab-separated `machine-samples.log` under the machine data folder, one
FNV-1a-checksummed batch line per machine sample (boot id, sequence, UTC time, uptime,
CPU percent, memory, disk and network totals; never app names or user identity). Appends
are bounded to 256 samples and flushed; reads ignore a torn final line, skip and count
interior corrupt lines, and reject an unknown header. Service registration and control
commands are built and parsed in `platform::service` (`NorlithCleanerRecorder`, automatic
start under `NT AUTHORITY\LocalService`, `--service` binary path, create/delete/start/stop/
query with injected runner tests, including an optional query that separates a missing service
from other failures). The service host (`platform::service_host`, launched by the same
executable with `--service`) registers the SCM handler, samples machine-wide CPU, memory and
aggregate network every two seconds, and flushes bounded checksummed batches to the machine
log; it accepts stop and shutdown, reports start/stop pending and running states, and never
opens personal stores. The machine log also has a bounded summary reader and an idempotent
delete.

Settings has a Boot recorder card under Data & maintenance backed by failing-safe shell
readback. The opt-in flag is persisted as `bootRecorderEnabled` (default off). Turning it on
requires confirming an explicit local-admin consent dialog that explains administrator
approval, machine totals readable by any local account before sign-in, and that personal app
usage stays per-account; confirming registers the automatic LocalService service when absent
and starts it. Turning it off stops a registered service and keeps data. Start service, Stop
service, Remove registration (confirmed) and Delete recorder data (confirmed) are separate
buttons with live enabled states, and the card shows service state, machine sample/boot
counts, stored size and newest sample time.

The first launch shows a welcome popup and then asks how long reading history should be kept;
finishing either choice sets `onboardingSeen`. A short "What's new" notice is shown once to an
existing profile when `whatsNewSeen` does not match the current notice identifier
(`WHATS_NEW_ID`), and every close path (confirm, cancel, dismiss) records it so the notice
never repeats uninvited. Settings → Data & maintenance offers "Show welcome again" and
"Show what's new" buttons that reopen the same dialogs; replaying never resets the seen state
and acknowledging an already-seen notice is a no-op. The welcome dialog offers Skip (marks
onboarding seen with default retention), the retention question's "Change in Settings"
opens Settings at the retention control, and the what's-new notice's "Open chart settings"
button marks it seen and opens Settings at the chart fill choice so the new controls can be
tried directly.

Displayed timeline buckets carry their explicit `[start, end)` interval and aggregate metadata
(average, min, max, observations and source resolution) from the shared bucket plan through
drawing, hover and hit testing. Hover tooltips name the interval, series and presentation
style, average, min, max and observation count, mark gaps as missing rather than zero, and
distinguish partial and live current buckets. A primary single click on a painted bar
(Bars/Grouped/Stacked or a Combo series drawn as Bars) drills into that bucket interval,
clamped to the selected range window and available history; a deferred double-click interval
cancels the drill so the reset gesture, resize handles, menus, popups, scrollbar drags and
other controls keep precedence. Inspection chooses the shared plan from stored history at
the finest resolution retained when the inspection starts and keeps that resolution through
pan, zoom and repeated drill clicks, so timestamps stay fixed while new telemetry records;
overlapping retained rollup buckets cover narrow windows instead of leaving them empty, and
if raw retention later ages out the inspected window the view falls back to the coarser
retained rollup rather than blanking. Repeated finer-bar clicks drill further while data
remains, and a single remaining source bucket shows the available aggregate with a clear
message such as "Only daily averages are available for this period." Inspection is transient
(not saved to settings), freezes the absolute window while new telemetry records, shows the
interval and resolution in the chart header and resumes to Following with the remembered Live
duration, height, presentation and Combo styles intact.

Three independent percentage scales are stored in the same file as `appUiScalePercent`
(80-150%, default 100, step 5), `appTextScalePercent` (80-125%, default 100, step 5) and
`railTextScalePercent` (80-140%, default 100, step 5). Loaded values are clamped to their
ranges, and missing or invalid entries use 100. App UI scale is a true layout and render
scale: the shell and pages lay out at the physical client DIP size divided by the scale,
that logical content is painted through a scaled Direct2D world transform, mouse input is
mapped back into logical coordinates for hit testing and dragging, accessibility bounds
are converted to physical screen pixels, and captures use the same layout and transform.
At 100% the transform is the identity. App text scale multiplies font sizes at the single
`Canvas::text` draw point and in the shared fitting, wrapping and tooltip measurement
helpers, so truncation, line wrapping and tooltip placement follow the drawn glyphs in
live painting and captures. Rail text scale scales the rail paint text helper and the
clipped label lengths for the rail, its hover card/popups and music/settings panels; rail
geometry and ring sizes remain controlled only by Rail size, and the settings rail preview
uses the same rail scale. Each control has minus/plus buttons and a stepped slider in
Settings and applies live while dragged or changed.

Usage history opens on the latest recorded archive day, falling back to today only when the
archive has no recorded days. Browsing calendar months changes the visible month without
selecting day one, so an older month is never mistaken for the selected date until a day is
picked. Calendar day dots and the selected-day summary use the same merged recorded-day
index as the recorded-days list (usage archive days plus metric-history day buckets), so a
readings-only day is visible in the calendar and reports its sample count, and the newest
recorded day is labelled "Latest recorded day" in the summary. Recent comparison
compares the selected day with the day before, prints both dates with formatted
durations/counts, omits the unrelated Metric samples row, and hides the rows when neither
day has recorded data.

## Known upstream failure modes

The upstream project has reports of the window freezing, of Optimize getting stuck, and of
tray deadlocks and busy-spins (issues #183, #190, #211; pull requests #204, #212). Those are
the failure modes this design is shaped against, and each one has a specific answer here:

| Failure mode | What stops it here |
|---|---|
| Window stops responding during a run | The native calls run on the thread pool, and progress is reported to the window between operations rather than from inside one |
| Optimize gets stuck and nothing runs again | Each operation is given 60 seconds to return. A call that does not come back is recorded as a failure and the run moves on, so the program stays usable instead of refusing every later run until it is restarted. The abandoned call is recorded against its operation, so that operation is refused by name until the call returns while everything else still runs; without it, repeated attempts would stack calls nobody waits for. A run cancelled while an operation is hung records that call the same way before the cancellation ends the run. Four tests drive an operation that never returns: the report and released gate, the operation after it still running, the refused operation accepted once its call returns, and a cancelled run whose abandoned call is still refused afterwards |
| A second run overlaps the first and the program wedges | The coordinator's gate refuses a second run instead of queueing it, and five regression tests check that a refused run, a cancelled run, a run that threw, a run disposed under, and a memory reading that failed all leave it usable |
| The tray icon's menu deadlocks the window | The tray window and the menu belong to the same thread as the window, and nothing waits for another thread while they are running |
| Polling that spins a core | There is no polling timer. The tool tip figure is published when the window takes a reading and stamped with the time it was read, and the icon is re-added when Explorer broadcasts rather than on a schedule |

These are design answers, not measurements. The window check proves the window answers a
message while idle; keeping it responsive during a run, and for hours, is what the manual
checklist is for, not CI.

## Still open

- Arranging code signing through SignPath Foundation. The route is free and the project is
  eligible once it has a release, but it needs the owner's account, a published signing
  policy and approval of each release. The reasoning is under Release shape.
