using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class SettingsSessionTests
{
    [Fact]
    public async Task Two_changes_at_once_both_survive()
    {
        // Each page sends its own change. The second one is computed while the first is
        // still being written, which is exactly where a change built from a stale copy
        // would drop the other.
        var store = new RecordingStore { HoldFirstSave = true };
        using var session = new SettingsSession(store);

        var theme = session.ChangeAsync(settings => settings with { Theme = AppTheme.Dark });

        await store.FirstSaveStarted;

        var tray = session.ChangeAsync(settings => settings with { CloseToTray = true });

        store.Release();

        await theme;
        await tray;

        Assert.Equal(AppTheme.Dark, session.Current.Theme);
        Assert.True(session.Current.CloseToTray);

        var last = store.LastSaved;
        Assert.Equal(AppTheme.Dark, last.Theme);
        Assert.True(last.CloseToTray);
    }

    [Fact]
    public async Task A_stale_guarded_change_writes_nothing_after_a_newer_one_lands()
    {
        // The drag was measured against the committed position 50 and queues behind a save
        // that is already holding the gate. That save commits 80 before the drag reaches
        // the gate, so the drag's guard no longer holds and it must write nothing.
        var store = new RecordingStore { HoldFirstSave = true };
        using var session = new SettingsSession(store);
        var announced = 0;
        session.Changed += (_, _) => announced++;

        var newer = session.ChangeAsync(settings => WithPosition(settings, 80));

        await store.FirstSaveStarted;

        var stale = session.ChangeIfAsync(
            settings => PositionOf(settings) == 50,
            settings => WithPosition(settings, 60));

        store.Release();

        await newer;

        Assert.False(await stale);
        Assert.Equal(1, store.Saves);
        Assert.Equal(80, PositionOf(session.Current));
        Assert.Equal(80, PositionOf(store.LastSaved));
        Assert.Equal(1, announced);
    }

    [Fact]
    public async Task A_guarded_change_writes_when_its_condition_still_holds()
    {
        var store = new RecordingStore();
        using var session = new SettingsSession(store);
        var announced = 0;
        session.Changed += (_, _) => announced++;

        var applied = await session.ChangeIfAsync(
            settings => PositionOf(settings) == 50,
            settings => WithPosition(settings, 60));

        Assert.True(applied);
        Assert.Equal(1, store.Saves);
        Assert.Equal(60, PositionOf(session.Current));
        Assert.Equal(60, PositionOf(store.LastSaved));
        Assert.Equal(1, announced);
    }

    [Fact]
    public async Task A_change_that_cannot_be_written_is_not_applied()
    {
        var store = new RecordingStore { SaveFailure = new IOException("The disk is full.") };
        using var session = new SettingsSession(store);

        var raised = 0;
        session.Changed += (_, _) => raised++;

        var thrown = await Record.ExceptionAsync(
            () => session.ChangeAsync(settings => settings with { Theme = AppTheme.Dark }));

        Assert.IsType<IOException>(thrown);
        Assert.Equal(AppTheme.System, session.Current.Theme);
        Assert.Equal(0, raised);
    }

    [Fact]
    public async Task A_change_is_current_by_the_time_it_is_announced()
    {
        // A handler reads the settings to update the window, so it must not observe the
        // value from before the change it was told about.
        var store = new RecordingStore();
        using var session = new SettingsSession(store);

        AppTheme observed = AppTheme.System;
        session.Changed += (_, _) => observed = session.Current.Theme;

        await session.ChangeAsync(settings => settings with { Theme = AppTheme.Light });

        Assert.Equal(AppTheme.Light, observed);
    }

    [Fact]
    public async Task A_change_cannot_replace_the_settings_with_nothing()
    {
        var store = new RecordingStore();
        using var session = new SettingsSession(store);

        await Assert.ThrowsAsync<InvalidOperationException>(
            () => session.ChangeAsync(_ => null!));

        Assert.Equal(0, store.Saves);
    }

    [Fact]
    public async Task The_selection_survives_a_change_that_only_touches_the_theme()
    {
        var store = new RecordingStore();
        using var session = new SettingsSession(store);

        await session.ChangeAsync(settings => settings with
        {
            Operations = [MemoryOperation.WorkingSets],
        });

        await session.ChangeAsync(settings => settings with { Theme = AppTheme.Dark });

        Assert.Equal([MemoryOperation.WorkingSets], session.Current.Operations);
        Assert.Equal(AppTheme.Dark, session.Current.Theme);
    }

    [Fact]
    public async Task Disposing_during_a_change_does_not_break_the_change()
    {
        // Closing the window while a setting is being written disposes the session. The
        // write is already in flight and releases the gate as its last act, and a release
        // against a disposed gate throws inside a handler during shutdown, which is the
        // worst place for this program to raise anything.
        var store = new RecordingStore { HoldFirstSave = true };
        var session = new SettingsSession(store);

        var change = session.ChangeAsync(settings => settings with { Theme = AppTheme.Dark });

        await store.FirstSaveStarted;

        session.Dispose();

        store.Release();

        await change;

        Assert.Equal(AppTheme.Dark, session.Current.Theme);
    }

    private static int PositionOf(CleanerSettings settings) =>
        (settings.Rail.Compact ?? RailCompactSettings.Default).PositionPercent;

    private static CleanerSettings WithPosition(CleanerSettings settings, int percent) =>
        settings with
        {
            Rail = settings.Rail with
            {
                Compact = (settings.Rail.Compact ?? RailCompactSettings.Default)
                    with { PositionPercent = percent },
            },
        };

    /// <summary>A store that records what it was given and can hold the first save open.</summary>
    private sealed class RecordingStore : ISettingsStore
    {
        private readonly List<CleanerSettings> _saves = [];
        private readonly TaskCompletionSource _firstSaveStarted = new();
        private readonly TaskCompletionSource _release = new();
        private int _saveCount;

        /// <summary>Completes when the first save has been entered.</summary>
        public Task FirstSaveStarted => _firstSaveStarted.Task;

        /// <summary>How many saves completed.</summary>
        public int Saves
        {
            get
            {
                lock (_saves)
                {
                    return _saves.Count;
                }
            }
        }

        /// <summary>The last settings written.</summary>
        public CleanerSettings LastSaved
        {
            get
            {
                lock (_saves)
                {
                    return _saves[^1];
                }
            }
        }

        /// <summary>When set, every save throws this instead of recording.</summary>
        public Exception? SaveFailure { get; init; }

        /// <summary>When set, the first save waits for <see cref="Release"/>.</summary>
        public bool HoldFirstSave { get; init; }

        /// <summary>Lets the held first save finish.</summary>
        public void Release() => _release.TrySetResult();

        public ValueTask<SettingsLoadResult> LoadAsync(CancellationToken cancellationToken = default) =>
            ValueTask.FromResult(new SettingsLoadResult { Settings = CleanerSettings.Default });

        public async ValueTask SaveAsync(
            CleanerSettings settings,
            CancellationToken cancellationToken = default)
        {
            var index = Interlocked.Increment(ref _saveCount);

            if (index == 1 && HoldFirstSave)
            {
                _firstSaveStarted.TrySetResult();
                await _release.Task.ConfigureAwait(false);
            }

            if (SaveFailure is not null)
            {
                throw SaveFailure;
            }

            lock (_saves)
            {
                _saves.Add(settings);
            }
        }
    }
}
