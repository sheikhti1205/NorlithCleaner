using System.Diagnostics;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Platform.Monitoring;
using NorlithCleaner.Services;

namespace NorlithCleaner;

/// <summary>
/// Reads every metric the rail shows, on one timer.
/// </summary>
/// <remarks>
/// <para>
/// There is one sampler in this program and this is it. It exists only while the rail is
/// enabled: with the rail off, nothing here is constructed and the program has no timer at
/// all, exactly as it did before the rail existed.
/// </para>
/// <para>
/// Sampling happens off the interface thread, because opening counters and asking the drive
/// for its free space can block, and a rail that stutters is worse than one showing a figure
/// a moment late. The result is handed back through <see cref="Sampled"/>, which the window
/// marshals to its own thread.
/// </para>
/// <para>
/// The memory reading is published through the same event the window uses, so the
/// notification-area tooltip shows the same figure whether the rail or the window took it.
/// </para>
/// </remarks>
public sealed class RailSampler : IDisposable
{
    private readonly ShellState _state;
    private readonly IMemorySnapshotProvider _memory;
    private readonly Func<IPdhSource> _createSource;
    private readonly TimeProvider _time;

    private CancellationTokenSource? _cancellation;
    private CpuSampler? _cpu;
    private GpuSampler? _gpu;
    private DiskSampler? _disk;
    private MediaSessionMonitor? _media;
    private MediaSample? _lastMedia;
    private volatile bool _attentive;
    private volatile bool _paused;
    private bool _disposed;

    /// <summary>Creates a sampler that has not started.</summary>
    /// <param name="state">Where readings are published.</param>
    /// <param name="memory">The memory reader the program already uses.</param>
    /// <param name="createSource">Makes one counter source per metric reader.</param>
    /// <param name="time">Where timestamps come from.</param>
    /// <exception cref="ArgumentNullException">An argument is null.</exception>
    public RailSampler(
        ShellState state,
        IMemorySnapshotProvider memory,
        Func<IPdhSource> createSource,
        TimeProvider time)
    {
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(memory);
        ArgumentNullException.ThrowIfNull(createSource);
        ArgumentNullException.ThrowIfNull(time);

        _state = state;
        _memory = memory;
        _createSource = createSource;
        _time = time;
    }

    /// <summary>Raised after each reading, on the thread that took it.</summary>
    public event EventHandler<RailSample>? Sampled;

    /// <summary>Whether the loop is running.</summary>
    public bool IsRunning => _cancellation is not null;

    /// <summary>Starts the loop, or does nothing when it is already running.</summary>
    public void Start()
    {
        if (_cancellation is not null || _disposed)
        {
            return;
        }

        _cancellation = new CancellationTokenSource();

        // The readers are created here rather than in the constructor so that a rail turned
        // off opens no counters, and turning it back on re-reads the adapter list.
        _cpu = new CpuSampler(_createSource(), _time);
        _gpu = new GpuSampler(_createSource(), _time);
        _disk = new DiskSampler(_createSource(), _time);
        _media = new MediaSessionMonitor();

        _ = Task.Run(() => LoopAsync(_cancellation.Token));
    }

    /// <summary>Stops the loop and closes every counter it opened.</summary>
    public void Stop()
    {
        var cancellation = _cancellation;
        _cancellation = null;

        if (cancellation is not null)
        {
            cancellation.Cancel();
            cancellation.Dispose();
        }

        _cpu?.Dispose();
        _gpu?.Dispose();
        _disk?.Dispose();
        _media?.Dispose();
        _cpu = null;
        _gpu = null;
        _disk = null;
        _media = null;
        _lastMedia = null;
    }

    /// <summary>Says whether the rail is being used, which chooses the cadence.</summary>
    /// <param name="attentive">Whether the rail is hovered, open or beside a visible window.</param>
    public void SetAttentive(bool attentive) => _attentive = attentive;

    /// <summary>Stops taking readings without closing the counters.</summary>
    /// <param name="paused">Whether the rail is hidden by another program.</param>
    public void SetPaused(bool paused) => _paused = paused;

    /// <summary>Starts or pauses whatever is playing.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> ToggleMediaAsync() =>
        _media?.TogglePlayPauseAsync() ?? Task.FromResult(false);

    /// <summary>Skips to the next track.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> NextMediaAsync() =>
        _media?.NextAsync() ?? Task.FromResult(false);

    /// <summary>Goes back to the previous track.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> PreviousMediaAsync() =>
        _media?.PreviousAsync() ?? Task.FromResult(false);

    /// <summary>Takes one reading now, on the calling thread.</summary>
    /// <returns>The reading, or null when the sampler is not running.</returns>
    public RailSample? SampleNow()
    {
        if (_cpu is null || _gpu is null || _disk is null)
        {
            return null;
        }

        var sample = Compose();

        Publish(sample);

        return sample;
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        Stop();
        Sampled = null;
    }

    private async Task LoopAsync(CancellationToken token)
    {
        // The first reading is taken as soon as the rail exists, so the gauges are filled in
        // before anyone can hover them.
        await TickAsync(token).ConfigureAwait(false);

        while (!token.IsCancellationRequested)
        {
            try
            {
                await Task.Delay(SamplingCadence.IntervalFor(_attentive), _time, token).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                return;
            }

            await TickAsync(token).ConfigureAwait(false);
        }
    }

    private async Task TickAsync(CancellationToken token)
    {
        if (_paused)
        {
            return;
        }

        try
        {
            var sample = await Task.Run(Compose, token).ConfigureAwait(false);

            Publish(sample);
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception exception) when (exception is not OutOfMemoryException)
        {
            // A reader that fails takes its own gauge down, never the rail: the reason is in
            // the sample it produced, and a crash here would take the whole program.
            Debug.WriteLine("rail sample failed: " + exception.Message);
        }

        // The media session is read separately because it is asynchronous, and it changes on
        // its own schedule: a track ending is not a reason to wait for the next tick to
        // notice. The last reading is carried into the next sample.
        if (_media is not null)
        {
            var media = await _media.ReadAsync().ConfigureAwait(false);

            _lastMedia = media.HasSession || media.State != MediaPlayback.None ? media : null;
        }
    }

    private RailSample Compose()
    {
        // AsTask first: a ValueTask may only be awaited once, and this runs inside Task.Run,
        // so blocking here is off the interface thread and safe.
        var memory = _memory.GetSnapshotAsync().AsTask().GetAwaiter().GetResult();
        var capturedAt = _time.GetUtcNow();

        var battery = BatterySampler.Sample();

        return new RailSample(
            _cpu!.Sample(),
            _gpu!.Sample(),
            memory,
            _disk!.Sample(),
            battery is { Present: true } ? battery : null,
            _lastMedia,
            capturedAt);
    }

    private void Publish(RailSample sample)
    {
        _state.PublishMemory(sample.Memory);
        Sampled?.Invoke(this, sample);
    }
}
