namespace NorlithCleaner.Core.Monitoring;

/// <summary>One stored second of the rail's short history, as the chart receives it.</summary>
/// <param name="Timestamp">When the reading was taken.</param>
/// <param name="Percent">The reading, or null when that reading was unavailable.</param>
/// <param name="BreakBefore">Whether the line must not join this point to the one before it.</param>
public sealed record RailHistoryPoint(
    DateTimeOffset Timestamp,
    double? Percent,
    bool BreakBefore);

/// <summary>
/// The rail's bounded one-minute history: one value per reading for each sampled second.
/// </summary>
/// <remarks>
/// <para>
/// The series belongs to the rail's lifetime, not to a card or a theme. It is kept in memory
/// only, cleared when the rail stops, and written from the rail's dispatcher thread so a
/// chart never reads a bucket while a sample is replacing it.
/// </para>
/// <para>
/// Buckets are one-second intervals keyed by the sample's capture time. A later sample in
/// the same second replaces the earlier one; a sample older than the newest accepted sample
/// is ignored. Nothing is fabricated for a second that produced no sample: the chart sees
/// only the buckets that exist and uses each point's timestamp to place it on elapsed wall
/// time.
/// </para>
/// </remarks>
public sealed class RailHistory
{
    /// <summary>How many seconds of history are kept.</summary>
    public const int WindowSeconds = 60;

    /// <summary>The most buckets that can be retained at once.</summary>
    public const int MaxBuckets = WindowSeconds + 1;

    /// <summary>A gap longer than this between two samples breaks the line.</summary>
    public const int GapSeconds = 4;

    /// <summary>How far the wall clock may step backward before the history is discarded.</summary>
    public const int ClockRegressionSeconds = 1;

    private const int ItemCount = 5;

    // A sample captured on another thread can arrive a moment before the dispatcher's next
    // wall-clock observation. Anything further ahead than this belongs to a timeline the clock
    // has already left behind, such as a sample published before a backward clock step.
    private static readonly TimeSpan FutureTolerance = TimeSpan.FromMilliseconds(250);

    private readonly SortedDictionary<long, Bucket> _buckets = [];
    private DateTimeOffset? _lastCapturedAt;
    private DateTimeOffset? _lastWallClock;
    private DateTimeOffset? _restartFrom;
    private long _captureFloor;
    private long _lastCaptureSequence;
    private bool _pendingBreak;

    /// <summary>How many buckets are currently retained.</summary>
    public int Count => _buckets.Count;

    /// <summary>Adds a published sample to the history.</summary>
    /// <param name="sample">The sample the rail just showed.</param>
    /// <remarks>
    /// A sample older than the newest one already accepted is a late delivery and is ignored
    /// whole, so it cannot move a bucket's timestamp backward or revive a retired value. A
    /// newer or equal timestamp in the same one-second bucket supersedes that bucket.
    /// </remarks>
    public void Add(RailSample sample)
    {
        ArgumentNullException.ThrowIfNull(sample);

        // A capture-number floor is the reset's memory of which samples were started on the
        // old timeline. A stale sample delayed until its timestamp overlaps the new clock
        // still carries an older number, while a timestamp alone cannot tell them apart.
        if (sample.CaptureSequence < _captureFloor)
        {
            return;
        }

        // Samples that carry a capture number also keep that order even inside one timeline,
        // so a delayed older capture cannot supersede a newer one in the same second.
        if (sample.CaptureSequence > 0
            && _lastCaptureSequence > 0
            && sample.CaptureSequence < _lastCaptureSequence)
        {
            return;
        }

        // After a backward clock step the next line must start from a sample captured on the
        // new timeline. A sample published before the step can still be in the dispatcher
        // queue, and its timestamp is ahead of the new clock; accepting it would both be a
        // stale point and push every real new-timeline sample out as older.
        if (_lastWallClock is { } observed
            && sample.CapturedAt - observed > FutureTolerance)
        {
            return;
        }

        if (_restartFrom is { } restart && sample.CapturedAt < restart)
        {
            return;
        }

        if (_lastCapturedAt is { } last && sample.CapturedAt < last)
        {
            return;
        }

        _lastCapturedAt = sample.CapturedAt;
        _restartFrom = null;

        if (sample.CaptureSequence > _lastCaptureSequence)
        {
            _lastCaptureSequence = sample.CaptureSequence;
        }

        var second = sample.CapturedAt.ToUnixTimeSeconds();
        var oldest = second - WindowSeconds;

        while (_buckets.Count > 0)
        {
            long? first = null;

            foreach (var key in _buckets.Keys)
            {
                first = key;
                break;
            }

            if (first is not { } expired || expired >= oldest)
            {
                break;
            }

            _buckets.Remove(expired);
        }

        var values = new double?[ItemCount];

        values[(int)RailItem.Cpu] = sample.Cpu.Total.Percent;
        values[(int)RailItem.Gpu] = sample.Gpu.Total.Percent;
        values[(int)RailItem.Memory] = sample.Memory.TotalPhysicalBytes == 0
            ? null
            : sample.Memory.UsedPhysicalBytes * 100.0 / sample.Memory.TotalPhysicalBytes;
        values[(int)RailItem.Disk] = sample.Disk.Activity.Percent;
        values[(int)RailItem.Battery] = sample.Battery?.Percent;

        _buckets.TryGetValue(second, out var existing);

        _buckets[second] = new Bucket(
            sample.CapturedAt,
            values,
            _pendingBreak || existing?.ForcedBreak == true);
        _pendingBreak = false;
    }

    /// <summary>Returns the stored series for one reading, oldest first.</summary>
    /// <param name="item">The reading to read from the history.</param>
    /// <param name="now">The current wall-clock time.</param>
    /// <returns>
    /// One point per retained bucket in the last minute, with a nullable value and whether a
    /// new line must begin at that point. The collection is a read-only snapshot.
    /// </returns>
    public IReadOnlyList<RailHistoryPoint> GetSeries(RailItem item, DateTimeOffset now)
    {
        var from = now - TimeSpan.FromSeconds(WindowSeconds);
        var result = new List<RailHistoryPoint>(_buckets.Count);
        RailHistoryPoint? previous = null;

        foreach (var bucket in _buckets.Values)
        {
            if (bucket.CapturedAt < from || bucket.CapturedAt > now)
            {
                continue;
            }

            var value = bucket.Value(item);
            var breakBefore = bucket.ForcedBreak;

            if (previous is { } prior)
            {
                breakBefore = breakBefore
                    || prior.Percent is null
                    || bucket.CapturedAt - prior.Timestamp > TimeSpan.FromSeconds(GapSeconds);
            }

            var point = new RailHistoryPoint(bucket.CapturedAt, value, breakBefore);
            result.Add(point);
            previous = point;
        }

        return result.AsReadOnly();
    }

    /// <summary>Marks the next accepted sample as the start of a new line.</summary>
    /// <remarks>
    /// Pause and resume, and suspend and wake, are moments when a line that joined the samples
    /// either side would claim a continuous measurement that was never taken.
    /// </remarks>
    public void MarkBreak()
    {
        _pendingBreak = true;
    }

    /// <summary>Records one wall-clock observation taken on the rail's dispatcher.</summary>
    /// <param name="wallClock">The wall-clock time the dispatcher observed.</param>
    /// <param name="captureWatermark">
    /// The sampler's last capture sequence at the moment of this observation; zero when the
    /// caller does not track capture order. A reset accepts only samples numbered above it.
    /// </param>
    /// <returns>True when the clock moved backward far enough to discard the history.</returns>
    /// <remarks>
    /// This is separate from publication on purpose: a clock set backward between two
    /// samples is a new timeline, not a late sample, and must not leave older points joined
    /// to newer ones. The next accepted sample starts the new history. The watermark is
    /// what separates a sample captured after the reset from one captured before it and
    /// delayed in the queue until the timestamps overlap.
    /// </remarks>
    public bool ObserveWallClock(DateTimeOffset wallClock, long captureWatermark = 0)
    {
        if (_lastWallClock is { } last
            && last - wallClock > TimeSpan.FromSeconds(ClockRegressionSeconds))
        {
            Clear();
            _lastWallClock = wallClock;
            _restartFrom = wallClock;
            _captureFloor = captureWatermark == long.MaxValue
                ? long.MaxValue
                : captureWatermark + 1;
            return true;
        }

        _lastWallClock = wallClock;
        return false;
    }

    /// <summary>Discards every stored point and forgets the last accepted sample.</summary>
    public void Clear()
    {
        _buckets.Clear();
        _lastCapturedAt = null;
        _lastWallClock = null;
        _restartFrom = null;
        _captureFloor = 0;
        _lastCaptureSequence = 0;
        _pendingBreak = false;
    }

    private sealed class Bucket
    {
        private readonly double?[] _values;

        public Bucket(DateTimeOffset capturedAt, double?[] values, bool forcedBreak)
        {
            CapturedAt = capturedAt;
            _values = values;
            ForcedBreak = forcedBreak;
        }

        public DateTimeOffset CapturedAt { get; }

        public bool ForcedBreak { get; }

        public double? Value(RailItem item) => _values[(int)item];
    }
}
