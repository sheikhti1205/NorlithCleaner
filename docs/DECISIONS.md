# Decisions

This file records what the program does and why, where the reason is not obvious from the
code. Where a sentence here disagrees with the code, the code is right and the sentence is a
defect.

## Where this differs from the starting plan

| Topic | The plan said | What this project does | Why |
|---|---|---|---|
| Name | Public name TBD; "Project Lucent" as a codename | **Norlith Cleaner** | Chosen by the project owner |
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

## Measured package size

Every row is a self-contained `win-x64` publish, measured in CI on `windows-2025-vs2026`.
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

The first launch still extracts the native Windows App SDK components to a temporary
folder, so "single file" describes what is downloaded, not a process that never writes to
disk. The 70.4 MB is the file on disk as CI publishes it; the download is whatever the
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
- The size of the runtime folder the first start unpacks, measured on every build.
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

Not yet exercised anywhere:

- The probe's rejection branch for C# 15. The installed SDK accepts the language version, so
  only the branch that records acceptance has run; a comment and a cleared exit code are what
  the rejected branch has instead.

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
- Anything specific to Windows 11 rather than Windows Server 2025, including the window
  manager's rounding and shadow on a themed desktop.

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

First launch costs something. `IncludeAllContentForSelfExtract` is set, which extracts the
bundled Windows App SDK components and the managed assemblies to a folder under `%TEMP%\.net`
before the window appears, and the SDK warns that this is a compatibility mode. The runtime
does not remove that folder when the program exits, and each build gets a folder of its own,
so the README's removal steps delete it. It stays because the WinUI framework expects its
native components and resource files on disk, and nothing here has been run on a desktop to
prove the alternative works. A release candidate that starts cleanly without it is the
evidence that would remove the line, and the warning with it.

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

## Rail

The rail is a thin strip at the left, right or top edge that opens into a monitor: the
processor, graphics, memory and disk rings, a battery ring when the machine has one, and a
media ring when something is playing. A pointer resting on a ring opens a card beside it; the
card is the detail behind the same reading, not a second screen. A top rail uses the full
width; a side rail uses part of the edge unless the whole edge is asked for. There is no
bottom rail.

The rail is deliberately small. The strip is 56 DIP wide and every reading takes a 62-DIP slot,
so five of them take about a third of a side edge rather than half of it. A reading's card is
240 DIP wide and as tall as the content in it, floored at 120 DIP, and the control sheet is 200
DIP wide with its own measured height. Each panel is a window of its own, sized to the panel
rather than to the largest thing it could ever hold. The strip's window is the strip, grown 16
DIP past the screen edge it sits on, so the corners on that edge fall off the screen and the
visible rail stays flush while the corners that face the desktop stay round. A card or the
sheet sits beside the strip with a 6-DIP gap, and the window manager rounds and shadows all
three windows. Every surface is an opaque theme brush, so a dark rail on a light desktop is
dark from edge to edge and nothing is translucent.

Each ring is drawn as a run of short arcs coloured along one green-amber-red ramp rather than
in a single accent per reading. The coloured part of the ring carries the reading's health at a
glance: green while it is ordinary, amber as it climbs, red when it is high, with the battery
ring running the same ramp the other way because a low charge is the bad end. The ramp is the
same in both themes; the label and the figure stay in the theme's text colour.

It floats above other windows by default. A reserved strip is offered as an alternative. The
strip is registered with the shell as an appbar, which offers the rectangle around other reserved
areas and lets the shell keep whatever has to stay clear; the strip itself is then pinned to its
screen edge so it sits flush rather than a few pixels in. The reservation counts only when the
shell grants all of it: the appbar calls report success either way, so the rail reads back the
rectangle it was actually given, and one that does not cover the strip the window occupies — a
rectangle shortened by the taskbar or another reserved area, or one shifted off the strip — is a
refusal, not a success. Where Windows refuses the registration or the reservation, the rail
floats instead of leaving a strip reserved for a window that is not keeping it there. Settings
reports the mode in force beside the stored request: a rail that is floating because the strip
was refused says so, the two retreat switches follow the mode in force while the rail is running,
and the stored request can still be cleared from the same box. The shell also tells an appbar
when the taskbar or another appbar on that edge changes; on that position-change notification the
rail asks for the same strip again, and gives the reservation back and floats if the whole of it
is no longer free. A reserved strip reserves only the rail's own thickness; the cards over the
desktop that float beside it are never reserved. While the strip is held the rail places itself
from the work area it read before the reservation, because the shell's work area afterwards
excludes the rail's own strip and would otherwise push it inward by its own width. A reserved
rail never hides or shrinks, because that would reflow the desktop around a window nobody can
see: while it is reserved, neither the thin-strip retreat nor the fullscreen retreat nor the
excluded-program retreat moves it, and the Settings switches that ask for them keep their stored
values for when the rail floats again.

Hovering never takes the keyboard, so a pointer crossing the edge of the screen cannot steal a
keystroke in the middle of typing. A click still activates the rail, which is what makes Escape
and Tab work in the control sheet. This rests on one platform behaviour no compiler can
confirm — that a window which never activates still receives hover and a deliberate click — so
the published program runs a spike on the build machine. A window of its own that never
activates keeps its hover and receives the click. Activating the control window is attempted
and reported as unprovable on a runner that refuses foreground changes for every window, so
that part of the real rail's click path is on the manual checklist rather than in CI. The same
is true of the crossing from a ring into its card: the spike places the card against the hover
target, while the shipped rail leaves a gap that the 400 ms close delay is meant to carry the
pointer across. The window procedure returns `MA_NOACTIVATE` for hover and `MA_ACTIVATE` for a
button down, so the two are decided separately rather than assumed to come as one.

The rail is three windows, one per surface, and each is exactly its own size. The strip window
is the strip: it never widens, so the space between the strip and a panel never belongs to it
and there is nothing there to paint. A card and the control sheet are windows of their own,
created with the rail, hidden until there is something to show, sized to the content they were
just given, owned by the strip so they stay above it and out of the task bar, and always on
top. That is what removed the pale rectangle. A window holding the strip, the gap and the card
had to cover the gap with something, and the platform will not make that something
see-through: WinUI keeps a window's background opaque and paints it behind the content, the
window region that had been cut to the surfaces did not address that layer, and the whole
rectangle showed. A window the size of one panel has no gap to cover, and its corners and
shadow come from the window manager rather than from a painted radius or a cut region. An
earlier build used an acrylic backdrop, which blurred the whole window rectangle and read as a
pale rounded panel over a coloured wallpaper; that is the shape that was reported, and no
version of the window-region path survived it.

Every panel is an opaque theme brush, so a dark rail on a light desktop is dark all the way
across because each window's requested theme comes from the app's own setting. The card never
takes the keyboard when it appears: the panel windows carry `WS_EX_NOACTIVATE`, and the
self-check fails the run when a panel's own window is the one in front after it opens. Because
nothing is see-through, the Background opacity setting has no meaning and is gone, together with
the stored value; a settings file that still carries the old field loads without it and is
written without it. The main window is painted the same way: its root is the page background
brush and its frame follows the theme setting through the DWM dark mode attribute, so a dark
window on a light system no longer keeps a white title bar.

Optimize is a gesture rather than a button: the memory ring cleans when clicked, and the middle
mouse button anywhere on the rail does the same. It runs the saved cleanup selection through
the same coordinator the window uses, so a run started from the rail and one started from the
window cannot overlap. The control sheet holds only placement, Settings and Exit; the launcher
list was taken out because it duplicated the window, and "Open Norlith" and "Hide rail" were
taken out because the icon and the auto-hide strip already do those jobs.

An excluded program hides the floating rail and stops the sampling while that program is in
front. A reserved strip is part of the desktop, so it stays where it is and the exclusion does
not move it; the list therefore applies to the floating rail, and Settings says so. Hiding for
a fullscreen program is a separate switch, and it also lives in floating mode only for the same
reason.

With the rail on, the rail and the notification area are the program: closing the main window
hides it rather than ending the program, and Exit is the only path that ends everything. At
sign-in the program starts with the rail and the icon and no main window, which is why the
sign-in task passes an argument rather than leaving the program to guess from the clock or the
input state.

The sampler exists only while the rail is enabled, and when it exists it is the single source
of the figures: the rail, the Overview page and the icon tooltip all read the same published
reading. A refresh asks the rail's sampler for a new reading instead of opening a second; when
nothing has been published yet the page shows the reading when it arrives rather than taking
one of its own. It samples at the attentive rate while the rail is hovered or open or the main
window is displayed, and at the quiet rate when neither is true. "Displayed" is read from the
window manager with the presenter state, because hiding, showing, minimizing and restoring do
not all raise the same platform event on current Windows App SDK versions. Trying to keep two
samplers in step would show one figure in the rail and another in the window. With the rail off
there is no timer at all, which is what the polling row below still means.

CI can prove that the settings parse and correct themselves, that the geometry puts a side
rail at the edge it was asked for and puts a card beside the strip rather than over it, that
the sampler aggregates engines and adapters and reports an unavailable counter as unavailable
rather than zero, that a window which never activates keeps its hover and takes a click, and
that the published program draws a right-edge rail whose picture is the rail: the strip
measured inside its own window, with the rings and their labels on it, and enough distinct
shades to tell a drawn rail from a blank panel. The open card, the control sheet and a card in
the dark theme are pictured as well, each through the handle of its own window, and each is
gated: a card or sheet that draws too little, a card whose window is taller than its content
needs, and a dark rail whose own share of the window is not dark, fail the run. That last gate
is the one that catches a light panel under a dark strip. Because a panel is a window of its
own, the picture of the card is the card and nothing else, and the width and height reported
beside it are that window's: a panel that filled the screen instead of sizing to its text, or a
window still carrying a rectangle around its content, shows up as those numbers rather than as
a shade somebody has to judge. What the desktop behind the rail looks like is the manual
checklist's job. The rail's picture also reports the share
carrying a ring's colour, but that figure is not a gate: the rail follows the theme, so a
light-theme rail is a light panel and a low reading can leave very little coloured ink in one
frame. It cannot prove the top
and left edges on a screen, that the figures match what the person sees, keyboard activation
on the runner, or how the rail feels to use; those are the manual checklist's job.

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
| Polling that spins a core | With the rail off there is no polling timer at all: the tool tip figure is published when the window takes a reading, and the icon is re-added when Explorer broadcasts rather than on a schedule. With the rail on there is one timer, it belongs to the rail, it samples at half rate while the rail is idle, and it stops entirely while a fullscreen or excluded program is in front. It is the only sampler, so nothing else has to poll to stay in step |

These are design answers, not measurements. The window check proves the window answers a
message while idle; keeping it responsive during a run, and for hours, is what the manual
checklist is for, not CI.

## Still open

- Arranging code signing through SignPath Foundation. The route is free and the project is
  eligible once it has a release, but it needs the owner's account, a published signing
  policy and approval of each release. The reasoning is under Release shape.
