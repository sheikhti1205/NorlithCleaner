# Release checklist

Run this against a release candidate on a real Windows 11 machine, before the first **stable**
release and after any change to the window, the notification area or the sign-in task. A
pre-release does not need a full pass of this list; a stable release does.

CI covers compilation, the analyzers, the unit tests, one run of every memory operation with
what each returned, the settings file, the sign-in task (including a task disabled, its
sign-in trigger disabled on its own, and both re-enabled), and the window: it starts the
published executable on the runner, proves the window appears and answers, closes it,
captures each page, and proves the notification-area icon comes back after the message
Explorer sends when it restarts. What is left here is everything that needs Windows 11,
a themed desktop, a real sign-in, a real Explorer restart, or hours of use. A stable release
candidate that has not been through this list is not a release candidate.

Record the commit being tested and the build it came from. "It worked" without either is
not a result.

## Before you start

- [ ] Windows 11, build 22000 or later, x64.
- [ ] An account that is a member of Administrators, for the launch and sign-in checks.
- [ ] A standard (non-administrator) account, for the one check that the elevation prompt
      actually appears rather than being skipped.
- [ ] A copy of Windows Memory Cleaner installed, for the import check. Optional; skip the
      import section if it is not there.
- [ ] The ZIP downloaded from the release page, extracted to a folder that is not inside
      another program's folder.
- [ ] Smart App Control is off, or its state is recorded. Where it is on, Windows may block an
      unsigned program it has no reputation for and offers no per-program exception, so the
      rest of this list cannot run on that machine. Note the state; do not turn the feature off
      for this check unless the machine is disposable.

## First launch

- [ ] The SmartScreen warning appears. It is expected: the executable is unsigned, and Windows
      has no reputation for it yet. With Smart App Control on, the program may be blocked
      instead, with no **Run anyway**; that is recorded under Before you start rather than
      worked around here.
- [ ] One elevation prompt. Not two, not one per operation.
- [ ] On the standard account, the prompt appears and asks for an administrator. Cancelling it
      starts nothing at all: no window, no process left behind.
- [ ] The window appears at a usable size with a navigation sidebar of fourteen pages: Overview,
      CPU, Memory, GPU & devices, NPU, Storage, Battery, Network, Usage history, Cleanup,
      Schedule, Activity, Settings and About. The brand button collapses and expands the
      sidebar, the sidebar scrolls to every page at minimum size, and the top bar Search button
      (or Ctrl+K) opens search.
- [ ] The same elevation prompt does not appear again when Clean runs.
- [ ] The title bar and taskbar show the program's own icon, not a blank page.

## Overview

- [ ] Installed, in use and available memory are shown, and add up: in use + available =
      installed, within rounding.
- [ ] The figures match Task Manager's Performance tab within a few tens of megabytes.
      They are read at a different moment, so they will not be identical.
- [ ] F5 or Ctrl+R refreshes the live readings, and Ctrl+Enter starts a cleanup from Overview.
- [ ] The Overview chart range and presentation controls change the chart, and Preview data
      labels previewed figures as Preview data rather than Live.
- [ ] The health alert card shows the current alert state, and Acknowledge alerts clears it.
- [ ] The CPU, Memory, GPU & devices, Storage and Battery pages show their live figures and
      charts, and say Unavailable where a source is missing rather than showing sample data.
- [ ] Start a run, open another page, and come back to Cleanup before it finishes: Cleanup
      says cleanup is running and Start cleanup stays unavailable until it ends.
- [ ] Start a run, open another page, and stay there until it finishes: coming back to Cleanup
      shows the fresh figures and the Last receipt of that run, and Activity lists the run.
- [ ] Clean with only the low-priority standby list selected completes, and reports the
      change in available memory.

## Cleanup

- [ ] Each operation shows its risk and what it costs to running programs.
- [ ] The Cleanup preset segment says Conservative for the default selection, Advanced when
      all eight are chosen, and Custom for anything in between; choosing a preset selects the
      matching operations.
- [ ] Deselecting everything leaves the previous selection in place and says so.
- [ ] With the settings file made read-only, changing the selection puts the toggles back
      to the selection still in use and says it could not be saved. Hard to force; check the
      screen and the file.
- [ ] Choosing Conservative puts back the default selection, which is the Conservative one,
      and saves it.
- [ ] The Cleanup preview card lists each selected operation's estimate or says Unavailable,
      and never labels the estimate Live.
- [ ] Start cleanup asks for confirmation; Cancel, Escape, or clicking outside the dialog
      cancels it and restores focus.
- [ ] After a run, the Last receipt card lists the operations from that run and its result.
- [ ] Running one risky operation (working sets) is noticed by other programs in the way the
      text says it will be. This is the point of the risk labels; check one of them.

## Activity

- [ ] Cleanup runs lists recorded runs with their source (manual or schedule), and Clear runs
      asks for confirmation before removing them.
- [ ] Export CSV and Export JSON open the Save dialog; Cancel writes nothing, a chosen path
      writes the selected range locally, and nothing is uploaded.
- [ ] Scheduled cleanup starts with no schedules, Add schedule creates a disabled one, and
      Enable, Disable and Remove work on each row. An enabled schedule records its run in
      Activity, and processes listed as protected are skipped by scheduled runs.

## Settings

- [ ] The theme choice offers Light, Dark, AMOLED and System; System follows Windows, AMOLED
      uses a true black canvas with dark cards, and the choice survives a restart.
- [ ] The settings page says settings are saved locally on this PC, and the settings file
      still shows the selection by name rather than by number.
- [ ] Edge rail turns the rail on and off, Rail side switches Left and Right, Rail size
      adjusts 34-68 DIP, Usage style switches Ring, Bar and Graph, and Rail items reorder or
      hide/show readings. The labelled rail preview shows the chosen side, size, position,
      style and items; rail changes apply immediately to the live rail.
- [ ] Health alerts adjusts the memory, disk, battery low and battery health thresholds and
      the cooldown; Tray notifications defaults off; Quiet mode suppresses tray balloons and
      shares the rail suppression gate; Quiet hours cycles through its daily presets.
- [ ] Data & maintenance lists the protected process names, Clear metric history and Clear
      usage history each ask for confirmation, and the dedicated About page explains every
      feature and honest limit without clipping.
- [ ] Start with Windows, turned on, creates a sign-in entry that points at this executable.
- [ ] Sign out and back in on an administrator account: the program starts elevated with no
      prompt. This is the whole reason for the scheduled task instead of a Run entry.
- [ ] Turning Start with Windows off removes the entry.
- [ ] The Start with Windows line says "Registered to start when you sign in." and says the
      entry would not start this copy when it does not.
- [ ] Disable the sign-in entry in Task Scheduler, reopen Settings: the switch is off and the
      line says the entry does not start this copy. Turning it on replaces the entry.
- [ ] Delete the sign-in entry in Task Scheduler, reopen Settings: the switch is off, and the
      settings file records it as off, because opening the page writes the machine's answer
      back. Nothing puts the old value back on the next launch.
- [ ] With the settings file made read-only, turning Start with Windows on reports that
      nothing was changed, and no sign-in entry is left behind.
- [ ] Make `schtasks.exe` fail while the sign-in entry exists (stopping the Task Scheduler
      service usually does it, though its recovery may restart the service): Settings says the
      state could not be read and disables the switch, rather than reporting "Not registered"
      over an entry that is still there. Hard to force; check the screen and the code path.

## Notification area

- [ ] With **Keep running when the window is closed** on, closing the window leaves the icon
      in the notification area and the program running in Task Manager.
- [ ] Left-clicking the icon brings the window back.
- [ ] Minimise the window first, then left-click the icon: the window comes back restored, not
      left minimised with the taskbar button flashing.
- [ ] Resting the pointer on the icon shows how much memory is in use of how much is
      installed, with the time that figure was read next to it.
- [ ] Right-clicking shows Open Norlith Cleaner, Clean now and Exit, at the pointer.
- [ ] Clean now brings the window forward and starts a run.
- [ ] Clean now while a run is already going: the window comes forward, it says a cleanup is
      already running, and Clean and Refresh stay disabled until that run reports.
- [ ] Exit ends the process.
- [ ] With the setting off, closing the window ends the process.
- [ ] **Restart Explorer** (Task Manager, Windows Explorer, Restart). The icon disappears and
      comes back on its own within a few seconds. Without this, the program becomes
      unreachable the first time Explorer crashes. CI proves the handler puts the icon back
      when the icon is gone and the message arrives; only this proves Explorer really sends
      that message to this window.
- [ ] With the setting on but the icon unavailable, closing the window still closes the
      program rather than hiding it. Hard to force; check the code path, not the screen.

## Import from Windows Memory Cleaner

- [ ] With Windows Memory Cleaner installed and configured, **Review what would be imported**
      lists its selection, what happens to start-with-Windows, and what is not carried over.
- [ ] Cancel changes nothing.
- [ ] Import replaces the selection and the sign-in choice, and the Overview and Cleanup
      pages reflect it.
- [ ] Delete or disable the sign-in entry in Task Scheduler, then import settings that had
      start-with-Windows on: the import recreates the entry. It reconciles the machine with
      what was imported, not the saved value with what was imported.
- [ ] With the settings file made read-only, Import reports that nothing was imported, the
      selection is unchanged, and no sign-in entry was created.
- [ ] With the sign-in entry in place and `schtasks.exe` failing (see the Settings note),
      Import reports that the operations were imported but the sign-in state could not be
      read, and the file still holds the sign-in value it had before the import.
- [ ] Windows Memory Cleaner still has its own settings afterwards.

## Diagnostics

- [ ] **Copy diagnostics** puts a readable block on the clipboard.
- [ ] It contains no user name, no computer name, no path and no list of running programs.
      Paste it somewhere and read it before attaching it to anything public.
- [ ] After a run with a failing operation, the report names the operation and its status.

## Single instance

- [ ] Launching the executable a second time brings the existing window forward instead of
      opening a second one.
- [ ] With the window hidden in the notification area, launching the executable again brings
      it back.
- [ ] With the window minimised, launching the executable again restores it rather than
      leaving it minimised.
- [ ] Nothing brings the window forward on its own: leave the program running in the
      notification area while you work in another program, and the window stays hidden, the
      other program keeps the keyboard, and the icon is still there. This is the check for a
      listener that mistakes its own timeout for a request; it was wrong once.

## Long session

- [ ] Leave the window open with the notification area icon for 24 hours. Memory use of the
      program itself should be flat, not climbing.
- [ ] Sleep and resume the machine. The window redraws, the icon is still there, and a clean
      still works.
- [ ] Change the display scale (125% to 150%) and back. Nothing overlaps or clips.

## Clean uninstall

- [ ] Turning Start with Windows off, closing the program, and deleting the extracted folder
      leaves nothing running and no scheduled task behind.
- [ ] After that, the only things the program wrote are `%LOCALAPPDATA%\Norlith Cleaner`
      and a task definition named
      `%TEMP%\norlith-task-<guid>.xml`, which is deleted after the attempt, whether Task
      Scheduler accepted it or not. The exceptions are an attempt that does not finish — a
      process that ends between writing that file and deleting it — and a delete that itself
      fails. The settings folder also holds `settings.json.tmp` while the file is being
      replaced, and that is gone once the replace finishes. Delete that folder and check
      that no task file is left; nothing of it remains. The page images and summary are written
      only when the program is started with `--self-check <folder>`, which the build does and a
      normal launch does not; that run also opens Settings, so it writes the settings file when
      the sign-in task and the file disagree.

- [ ] With the settings file made read-only, delete the sign-in entry in Task Scheduler and
      reopen Settings: the switch shows the machine, and the page says the saved setting could
      not be brought in line. The copied diagnostics name the saved value and the machine's
      value separately.
- [ ] Delete the settings file by hand: the program starts with its default selection and no
      warning that is not already explained.
