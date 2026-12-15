namespace NorlithCleaner.Core.Settings;

/// <summary>
/// The settings in force, and the one place that writes them.
/// </summary>
/// <remarks>
/// <para>
/// Every change is expressed as a function applied to the settings that are current when
/// the change runs, and changes run one at a time. That pairing is what makes an update
/// safe to make from two places at once: a change computed from a stale copy cannot drop a
/// change that landed while it was waiting, because it is never computed from a stale copy.
/// </para>
/// <para>
/// A change is written before it is applied. If the file cannot be written, the change is
/// not applied, so what the window shows and what the file says cannot disagree after a
/// failed save.
/// </para>
/// <para>
/// <see cref="Changed"/> is raised after the change has been written and applied, and after
/// the next change is allowed in, so a handler can read <see cref="Current"/> and is not able
/// to deadlock the queue by starting a change of its own from inside the notification.
/// </para>
/// </remarks>
public sealed class SettingsSession : IDisposable
{
    private readonly ISettingsStore _store;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private CleanerSettings _current = CleanerSettings.Default;
    private int _inFlight;
    private bool _disposed;

    /// <summary>Creates a session over one store.</summary>
    /// <param name="store">Where the settings are read from and written to.</param>
    public SettingsSession(ISettingsStore store)
    {
        ArgumentNullException.ThrowIfNull(store);

        _store = store;
    }

    /// <summary>The settings in force.</summary>
    public CleanerSettings Current => _current;

    /// <summary>What was wrong with the stored settings, shown once at startup.</summary>
    public string? LoadWarning { get; private set; }

    /// <summary>Raised after a change has been written and applied.</summary>
    public event EventHandler? Changed;

    /// <summary>Reads the stored settings. Never throws for a bad file.</summary>
    /// <param name="cancellationToken">Cancels the read.</param>
    public async Task LoadAsync(CancellationToken cancellationToken = default)
    {
        var loaded = await _store.LoadAsync(cancellationToken).ConfigureAwait(true);

        _current = loaded.Settings;
        LoadWarning = loaded.Warning;
    }

    /// <summary>
    /// Applies a change to the current settings and writes the result.
    /// </summary>
    /// <param name="change">The change, applied to the settings in force.</param>
    /// <param name="cancellationToken">Cancels the wait and the write.</param>
    /// <exception cref="ArgumentNullException"><paramref name="change"/> is null.</exception>
    /// <exception cref="IOException">The change could not be written.</exception>
    /// <exception cref="UnauthorizedAccessException">The change could not be written.</exception>
    public async Task ChangeAsync(
        Func<CleanerSettings, CleanerSettings> change,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(change);

        await ChangeCoreAsync(stillApplies: null, change, cancellationToken).ConfigureAwait(true);
    }

    /// <summary>
    /// Applies a change only when the settings in force still satisfy a condition.
    /// </summary>
    /// <param name="stillApplies">
    /// Checked against the settings in force once the gate is held, before the change runs.
    /// </param>
    /// <param name="change">The change, applied to the settings in force when the check holds.</param>
    /// <param name="cancellationToken">Cancels the wait and the write.</param>
    /// <returns>
    /// True when the change was written and applied; false when a newer change had already
    /// landed and the condition no longer held.
    /// </returns>
    /// <exception cref="ArgumentNullException">
    /// <paramref name="stillApplies"/> or <paramref name="change"/> is null.
    /// </exception>
    /// <exception cref="IOException">The change could not be written.</exception>
    /// <exception cref="UnauthorizedAccessException">The change could not be written.</exception>
    /// <remarks>
    /// A caller that computed a value from an older copy of the settings cannot know what
    /// landed while it waited for the gate. This method lets that caller state what it
    /// expects to still be true; the check and the write then happen under one hold of the
    /// gate, so a queued stale change can neither overwrite a newer one nor announce itself.
    /// </remarks>
    public async Task<bool> ChangeIfAsync(
        Func<CleanerSettings, bool> stillApplies,
        Func<CleanerSettings, CleanerSettings> change,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(stillApplies);
        ArgumentNullException.ThrowIfNull(change);

        return await ChangeCoreAsync(stillApplies, change, cancellationToken).ConfigureAwait(true);
    }

    private async Task<bool> ChangeCoreAsync(
        Func<CleanerSettings, bool>? stillApplies,
        Func<CleanerSettings, CleanerSettings> change,
        CancellationToken cancellationToken)
    {
        var applied = false;

        // Counted so that Dispose can tell whether a change is still on its way out. A
        // change releases the gate as its last act, and a release against a gate that was
        // disposed underneath it throws from inside a handler during shutdown.
        Interlocked.Increment(ref _inFlight);

        try
        {
            // Resuming where the caller was is deliberate: this class raises Changed, and
            // the handlers of that event are the window's, which must run on the interface
            // thread.
            await _gate.WaitAsync(cancellationToken).ConfigureAwait(true);

            try
            {
                if (stillApplies is not null && !stillApplies(_current))
                {
                    return false;
                }

                var next = change(_current)
                    ?? throw new InvalidOperationException("A settings change produced no settings.");

                // Written first: a change that cannot be stored is not applied, so the
                // window never shows a setting that the next launch will not have.
                await _store.SaveAsync(next, cancellationToken).ConfigureAwait(true);

                _current = next;
                applied = true;
            }
            finally
            {
                _gate.Release();
            }
        }
        finally
        {
            Interlocked.Decrement(ref _inFlight);
        }

        if (applied)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }

        return applied;
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        // A change that is still running keeps the gate until it finishes. The gate is a
        // semaphore with nothing unmanaged behind it unless a wait handle was asked for, so
        // leaving it to be collected costs nothing; disposing it here would make the
        // release in the running change throw.
        if (Volatile.Read(ref _inFlight) == 0)
        {
            _gate.Dispose();
        }

        GC.SuppressFinalize(this);
    }
}
