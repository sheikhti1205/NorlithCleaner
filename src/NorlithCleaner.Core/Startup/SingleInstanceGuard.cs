namespace NorlithCleaner.Core.Startup;

/// <summary>
/// Makes sure one copy of the program is open, and lets a later launch bring that copy to
/// the front instead of starting a second one.
/// </summary>
/// <remarks>
/// <para>
/// Two copies cleaning at the same time would run the same native calls against the same
/// memory and report two different before-and-after figures, so the second launch is not a
/// second window: it signals the first one and leaves.
/// </para>
/// <para>
/// The name is session-local. A second user signed in on the same PC runs their own copy,
/// which is correct: the memory figures are the machine's, but the settings and the window
/// belong to the account.
/// </para>
/// </remarks>
public sealed class SingleInstanceGuard : IDisposable
{
    private readonly Mutex _mutex;
    private readonly EventWaitHandle _activation;
    private readonly CancellationTokenSource _stop = new();
    private readonly WaitHandle[] _handles;
    private Thread? _listener;
    private volatile bool _disposed;

    /// <summary>
    /// Takes the instance name, or finds it already taken.
    /// </summary>
    /// <param name="name">A name unique to this program within the session.</param>
    public SingleInstanceGuard(string name)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);

        _mutex = new Mutex(initiallyOwned: false, "Local\\" + name, out var createdNew);
        _activation = new EventWaitHandle(
            initialState: false,
            EventResetMode.AutoReset,
            "Local\\" + name + ".activate");

        // Built here, before any thread exists. The listener runs this array through a field
        // rather than reading the token's handle, because a token read after disposal throws
        // and an exception on that thread would end the process.
        _handles = new WaitHandle[] { _activation, _stop.Token.WaitHandle };

        IsFirstInstance = createdNew;
    }

    /// <summary>Whether this process is the one that owns the name.</summary>
    public bool IsFirstInstance { get; }

    /// <summary>
    /// Raised on a worker thread when another launch asked for this one to come forward.
    /// </summary>
    /// <remarks>
    /// The handler runs off the interface thread, so it must hand the request on instead of
    /// touching a window from here.
    /// </remarks>
    public event EventHandler? ActivationRequested;

    /// <summary>
    /// Asks the copy that owns the name to come forward. Called by the second launch, which
    /// exits afterwards.
    /// </summary>
    public void SignalOwner()
    {
        if (_disposed)
        {
            return;
        }

        try
        {
            _activation.Set();
        }
        catch (ObjectDisposedException)
        {
            // The owner closed between the check and the signal. There is nobody left to
            // bring forward, which is what this call was for.
        }
    }

    /// <summary>Starts listening for later launches.</summary>
    /// <exception cref="InvalidOperationException">
    /// This process is not the one that owns the name.
    /// </exception>
    public void Listen()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);

        if (!IsFirstInstance)
        {
            throw new InvalidOperationException("Only the copy that owns the name can listen.");
        }

        if (_listener is not null)
        {
            return;
        }

        _listener = new Thread(ListenLoop)
        {
            IsBackground = true,
            Name = "Norlith Cleaner activation listener",
        };

        _listener.Start();
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        _stop.Cancel();
        _activation.Set();

        // The listener is asked to leave before the handles are closed. Signalling the
        // activation handle wakes it even if the cancel signal has not been seen yet, and the
        // loop then sees the disposed flag and returns. The join is bounded because a stuck
        // listener must not hold up exit; if it does time out, the ObjectDisposedException
        // catch inside the loop is what keeps the closing handles from ending the process.
        if (_listener is not null && _listener != Thread.CurrentThread)
        {
            _ = _listener.Join(ListenerShutdownTimeout);
        }

        _stop.Dispose();
        _activation.Dispose();
        _mutex.Dispose();
    }

    /// <summary>The name this program uses.</summary>
    public const string DefaultName = "NorlithCleaner.instance";

    /// <summary>How long the listener is given to leave its wait when the guard is disposed.</summary>
    private static readonly TimeSpan ListenerShutdownTimeout = TimeSpan.FromSeconds(2);

    /// <summary>The position of the activation handle in the array the listener waits on.</summary>
    private const int ActivationHandle = 0;

    private void ListenLoop()
    {
        while (true)
        {
            int signalled;

            try
            {
                // The timeout is not a request. It exists so the loop notices disposal that
                // did not come with a signal, and treating it as one would bring the window
                // forward once a second.
                signalled = WaitHandle.WaitAny(_handles, TimeSpan.FromSeconds(1));
            }
            catch (ObjectDisposedException)
            {
                // The program is closing and the wait it was inside has been torn down.
                return;
            }

            if (_disposed || _stop.IsCancellationRequested)
            {
                return;
            }

            if (signalled == ActivationHandle)
            {
                ActivationRequested?.Invoke(this, EventArgs.Empty);
            }
        }
    }
}
