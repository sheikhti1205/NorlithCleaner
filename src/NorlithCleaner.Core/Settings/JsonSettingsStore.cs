using System.Globalization;
using System.Text.Json;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Operations;

namespace NorlithCleaner.Core.Settings;

/// <summary>
/// Stores the settings as JSON in one file.
/// </summary>
/// <remarks>
/// <para>
/// The file is meant to be readable and hand-editable. Operations are written by name
/// rather than by number, so adding an operation in the middle of the enum cannot
/// silently change what an existing file means, and a name this version does not know is
/// dropped with a warning instead of discarding every other setting.
/// </para>
/// <para>
/// A save writes a temporary file and then replaces the real one, so a crash during a save
/// leaves either the old file or the new one and never a truncated file.
/// </para>
/// </remarks>
public sealed class JsonSettingsStore : ISettingsStore
{
    /// <summary>The version written in the file, so a future format can be recognised.</summary>
    public const int CurrentVersion = 1;

    private static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        PropertyNameCaseInsensitive = true,
        WriteIndented = true,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
    };

    private readonly string _path;

    /// <summary>Creates a store backed by one file.</summary>
    /// <param name="path">Full path of the settings file.</param>
    public JsonSettingsStore(string path)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);

        _path = path;
    }

    /// <summary>The file this store reads and writes.</summary>
    public string FilePath => _path;

    /// <inheritdoc />
    public async ValueTask<SettingsLoadResult> LoadAsync(CancellationToken cancellationToken = default)
    {
        string json;

        try
        {
            if (!File.Exists(_path))
            {
                return new SettingsLoadResult { Settings = CleanerSettings.Default };
            }

            json = await File.ReadAllTextAsync(_path, cancellationToken).ConfigureAwait(false);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return Fallback("The settings file could not be read: " + exception.Message);
        }

        if (string.IsNullOrWhiteSpace(json))
        {
            return new SettingsLoadResult { Settings = CleanerSettings.Default };
        }

        SettingsDocument? document;

        try
        {
            document = JsonSerializer.Deserialize<SettingsDocument>(json, Options);
        }
        catch (JsonException exception)
        {
            return Fallback("The settings file is not valid JSON: " + exception.Message);
        }

        if (document is null)
        {
            return Fallback("The settings file was empty.");
        }

        var warnings = new List<string>();

        if (document.Version > CurrentVersion)
        {
            warnings.Add(
                "The settings file was written by a newer version of the program (format "
                + document.Version.ToString(CultureInfo.InvariantCulture)
                + ").");
        }

        var dropped = new List<string>();
        var operations = new List<MemoryOperation>();

        foreach (var name in document.Operations ?? [])
        {
            if (string.IsNullOrWhiteSpace(name))
            {
                continue;
            }

            if (Enum.TryParse<MemoryOperation>(name, ignoreCase: true, out var operation)
                && Enum.IsDefined(operation))
            {
                if (!operations.Contains(operation))
                {
                    operations.Add(operation);
                }
            }
            else
            {
                dropped.Add(name);
            }
        }

        if (dropped.Count > 0)
        {
            warnings.Add(
                "These operations in the settings file are not recognised and were ignored: "
                + string.Join(", ", dropped)
                + ".");
        }

        var selected = operations.Count == 0
            ? MemoryOperationCatalog.DefaultSelection
            : MemoryOperationCatalog.InExecutionOrder(operations);

        if (operations.Count == 0)
        {
            warnings.Add("The default selection is in use.");
        }

        return new SettingsLoadResult
        {
            Settings = new CleanerSettings
            {
                Operations = selected,
                RunAtLogon = document.RunAtLogon,
                Theme = ParseTheme(document.Theme),
                CloseToTray = document.CloseToTray,
                Rail = ParseRail(document.Rail),
            },
            Warning = warnings.Count == 0 ? null : string.Join(" ", warnings),
        };
    }

    /// <inheritdoc />
    public async ValueTask SaveAsync(CleanerSettings settings, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(settings);

        var document = new SettingsDocument
        {
            Version = CurrentVersion,
            Operations = [.. settings.Operations.Select(operation => Enum.GetName(operation) ?? string.Empty)],
            RunAtLogon = settings.RunAtLogon,
            Theme = Enum.GetName(settings.Theme) ?? nameof(AppTheme.System),
            CloseToTray = settings.CloseToTray,
            Rail = DescribeRail(settings.Rail),
        };

        var json = JsonSerializer.Serialize(document, Options);

        var directory = System.IO.Path.GetDirectoryName(_path);

        if (!string.IsNullOrEmpty(directory))
        {
            Directory.CreateDirectory(directory);
        }

        var temporary = _path + ".tmp";

        await File.WriteAllTextAsync(temporary, json, cancellationToken).ConfigureAwait(false);

        // Replacing the real file in one step is what makes a crash during the save
        // recoverable: the settings file is either the old contents or the new ones.
        File.Move(temporary, _path, overwrite: true);
    }

    private static SettingsLoadResult Fallback(string warning) => new()
    {
        Settings = CleanerSettings.Default,
        Warning = warning,
    };

    private static AppTheme ParseTheme(string? value) =>
        Enum.TryParse<AppTheme>(value, ignoreCase: true, out var theme) && Enum.IsDefined(theme)
            ? theme
            : AppTheme.System;

    /// <summary>
    /// Reads the rail block, treating an absent block as the default rail rather than as a
    /// problem: a file written before the rail existed is a normal file.
    /// </summary>
    /// <remarks>
    /// Nothing here rejects the file. An unknown edge or mode and an impossible opacity are
    /// corrected by <see cref="RailSettings.Sanitized"/>, and the rest of the settings load
    /// unchanged.
    /// </remarks>
    private static RailSettings ParseRail(RailDocument? document)
    {
        if (document is null)
        {
            return RailSettings.Default;
        }

        return new RailSettings
        {
            Enabled = document.Enabled,
            AutoHide = document.AutoHide,
            Edge = ParseEdge(document.Edge),
            Mode = ParseMode(document.Mode),
            FullEdge = document.FullEdge,
            HideInFullscreen = document.HideInFullscreen,
            OpacityPercent = document.OpacityPercent,
            DisplayDeviceName = document.DisplayDeviceName,
            ExcludedApps = document.ExcludedApps ?? [],
        }.Sanitized();
    }

    private static RailEdge ParseEdge(string? value) =>
        Enum.TryParse<RailEdge>(value, ignoreCase: true, out var edge) && Enum.IsDefined(edge)
            ? edge
            : RailEdge.Right;

    private static RailMode ParseMode(string? value) =>
        Enum.TryParse<RailMode>(value, ignoreCase: true, out var mode) && Enum.IsDefined(mode)
            ? mode
            : RailMode.Overlay;

    private static RailDocument DescribeRail(RailSettings rail) => new()
    {
        Enabled = rail.Enabled,
        AutoHide = rail.AutoHide,
        Edge = Enum.GetName(rail.Edge),
        Mode = Enum.GetName(rail.Mode),
        FullEdge = rail.FullEdge,
        HideInFullscreen = rail.HideInFullscreen,
        OpacityPercent = rail.OpacityPercent,
        DisplayDeviceName = rail.DisplayDeviceName,
        ExcludedApps = [.. rail.ExcludedApps],
    };

    /// <summary>The shape of the file on disk.</summary>
    private sealed record SettingsDocument
    {
        public int Version { get; init; } = CurrentVersion;

        public IReadOnlyList<string>? Operations { get; init; }

        public bool RunAtLogon { get; init; }

        public string? Theme { get; init; }

        public bool CloseToTray { get; init; }

        public RailDocument? Rail { get; init; }
    }

    /// <summary>The rail block of the file on disk.</summary>
    private sealed record RailDocument
    {
        public bool Enabled { get; init; }

        public bool AutoHide { get; init; }

        public string? Edge { get; init; }

        public string? Mode { get; init; }

        public bool FullEdge { get; init; }

        // Defaults to true so a rail block that omits the field, or one written before the
        // field existed, still hides over a fullscreen window; an explicit false still
        // parses as false.
        public bool HideInFullscreen { get; init; } = true;

        public int OpacityPercent { get; init; }

        public string? DisplayDeviceName { get; init; }

        public IReadOnlyList<string>? ExcludedApps { get; init; }
    }
}
