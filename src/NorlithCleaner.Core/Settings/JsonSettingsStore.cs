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
    /// Nothing here rejects the file. An unknown edge or mode is corrected by
    /// <see cref="RailSettings.Sanitized"/>, and the rest of the settings load unchanged.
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
            DisplayDeviceName = document.DisplayDeviceName,
            ExcludedApps = document.ExcludedApps ?? [],
            Compact = ParseCompact(document.Compact),
            Appearance = ParseAppearance(document.Appearance),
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
        DisplayDeviceName = rail.DisplayDeviceName,
        ExcludedApps = [.. rail.ExcludedApps],

        // Written through the same reader-shaped element the loader accepts, so the file's
        // compact block keeps its camelCase members without a second serialization path.
        Compact = JsonSerializer.SerializeToElement(
            DescribeCompact((rail.Compact ?? RailCompactSettings.Default).Sanitized()),
            Options),
        Appearance = JsonSerializer.SerializeToElement(
            DescribeAppearance((rail.Appearance ?? RailAppearanceSettings.Default).Sanitized()),
            Options),
    };

    /// <summary>
    /// Reads the compact block, correcting each member on its own.
    /// </summary>
    /// <remarks>
    /// Deserializing the block as a typed object would turn one wrong member into a failed
    /// file, and the rest of the settings would go with it. Reading the members by hand
    /// keeps a number that is a string to a default instead of a reason to lose the rail.
    /// A block that is not an object is the default block.
    /// </remarks>
    private static RailCompactSettings ParseCompact(JsonElement? element)
    {
        if (element is not JsonElement block || block.ValueKind != JsonValueKind.Object)
        {
            return RailCompactSettings.Default;
        }

        var fallback = RailCompactSettings.Default;

        return new RailCompactSettings
        {
            Density = ParseDensity(block, fallback.Density),
            VisibleItemCount = ReadInteger(block, "visibleItemCount", fallback.VisibleItemCount),
            Order = ReadItems(block, "order", fallback.Order),
            EnabledItems = ReadItems(block, "enabledItems", fallback.EnabledItems),
            PositionPercent = ReadInteger(block, "positionPercent", fallback.PositionPercent),
            HandleWidthDips = ReadInteger(block, "handleWidthDips", fallback.HandleWidthDips),
            HandleHeightDips = ReadInteger(block, "handleHeightDips", fallback.HandleHeightDips),
            RevealDelayMs = ReadInteger(block, "revealDelayMs", fallback.RevealDelayMs),
            AutoHideDelayMs = ReadInteger(block, "autoHideDelayMs", fallback.AutoHideDelayMs),
            CardCloseDelayMs = ReadInteger(block, "cardCloseDelayMs", fallback.CardCloseDelayMs),
            ShowHideButton = ReadBoolean(block, "showHideButton", fallback.ShowHideButton),
        }.Sanitized();
    }

    private static RailDensity ParseDensity(JsonElement block, RailDensity fallback)
    {
        if (!TryGetMember(block, "density", out var value)
            || value.ValueKind != JsonValueKind.String)
        {
            return fallback;
        }

        return TryParseName<RailDensity>(value.GetString(), out var density) ? density : fallback;
    }

    /// <summary>
    /// Reads the appearance block, judging each colour on its own.
    /// </summary>
    /// <remarks>
    /// A block that is missing, or that is not an object, is the default appearance: a file
    /// written before colours existed is a normal file. One unreadable colour costs that
    /// colour, not the block, which is why the members are read one at a time.
    /// </remarks>
    private static RailAppearanceSettings ParseAppearance(JsonElement? element)
    {
        if (element is not JsonElement block || block.ValueKind != JsonValueKind.Object)
        {
            return RailAppearanceSettings.Default;
        }

        return new RailAppearanceSettings
        {
            Preset = ReadPreset(block),
            Cpu = ReadColor(block, "cpu"),
            Gpu = ReadColor(block, "gpu"),
            Memory = ReadColor(block, "memory"),
            Disk = ReadColor(block, "disk"),
            Battery = ReadColor(block, "battery"),
        }.Sanitized();
    }

    private static RailColorPreset ReadPreset(JsonElement block)
    {
        if (!TryGetMember(block, "preset", out var value) || value.ValueKind != JsonValueKind.String)
        {
            return RailAppearanceSettings.Default.Preset;
        }

        return TryParseName<RailColorPreset>(value.GetString(), out var preset)
            ? preset
            : RailAppearanceSettings.Default.Preset;
    }

    private static string? ReadColor(JsonElement block, string name)
    {
        if (!TryGetMember(block, name, out var value) || value.ValueKind != JsonValueKind.String)
        {
            return null;
        }

        // Kept as written when it is a colour: Sanitized decides the canonical spelling, so a
        // lowercase colour is the same colour here and in the file after the next save.
        return value.GetString();
    }

    private static int ReadInteger(JsonElement block, string name, int fallback)
    {
        if (!TryGetMember(block, name, out var value)
            || value.ValueKind != JsonValueKind.Number
            || !value.TryGetInt32(out var number))
        {
            return fallback;
        }

        return number;
    }

    private static bool ReadBoolean(JsonElement block, string name, bool fallback)
    {
        if (!TryGetMember(block, name, out var value))
        {
            return fallback;
        }

        return value.ValueKind switch
        {
            JsonValueKind.True => true,
            JsonValueKind.False => false,
            _ => fallback,
        };
    }

    private static IReadOnlyList<RailItem> ReadItems(
        JsonElement block,
        string name,
        IReadOnlyList<RailItem> fallback)
    {
        if (!TryGetMember(block, name, out var value) || value.ValueKind != JsonValueKind.Array)
        {
            return fallback;
        }

        var items = new List<RailItem>();

        foreach (var entry in value.EnumerateArray())
        {
            if (entry.ValueKind != JsonValueKind.String)
            {
                continue;
            }

            if (!TryParseName<RailItem>(entry.GetString(), out var item)
                || items.Contains(item))
            {
                continue;
            }

            items.Add(item);
        }

        return items;
    }

    /// <summary>Finds a member by name, ignoring case, as the typed reader does.</summary>
    private static bool TryGetMember(JsonElement block, string name, out JsonElement value)
    {
        foreach (var property in block.EnumerateObject())
        {
            if (string.Equals(property.Name, name, StringComparison.OrdinalIgnoreCase))
            {
                value = property.Value;
                return true;
            }
        }

        value = default;
        return false;
    }

    /// <summary>
    /// Parses an enum name and refuses a number written as text.
    /// </summary>
    /// <remarks>
    /// <see cref="Enum.TryParse{TEnum}(string, bool, out TEnum)"/> accepts "2" and returns the
    /// value behind it. A number in a file is a file written by something that did not know
    /// the names, and the names are the format, so it is not accepted here.
    /// </remarks>
    private static bool TryParseName<TEnum>(string? text, out TEnum value)
        where TEnum : struct, Enum
    {
        value = default;

        if (string.IsNullOrWhiteSpace(text)
            || int.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out _))
        {
            return false;
        }

        return Enum.TryParse(text, ignoreCase: true, out value) && Enum.IsDefined(value);
    }

    private static CompactDocument DescribeCompact(RailCompactSettings compact) => new()
    {
        Density = Enum.GetName(compact.Density),
        VisibleItemCount = compact.VisibleItemCount,
        Order = [.. compact.Order.Select(item => Enum.GetName(item) ?? string.Empty)],
        EnabledItems = [.. compact.EnabledItems.Select(item => Enum.GetName(item) ?? string.Empty)],
        PositionPercent = compact.PositionPercent,
        HandleWidthDips = compact.HandleWidthDips,
        HandleHeightDips = compact.HandleHeightDips,
        RevealDelayMs = compact.RevealDelayMs,
        AutoHideDelayMs = compact.AutoHideDelayMs,
        CardCloseDelayMs = compact.CardCloseDelayMs,
        ShowHideButton = compact.ShowHideButton,
    };

    private static AppearanceDocument DescribeAppearance(RailAppearanceSettings appearance) => new()
    {
        Preset = Enum.GetName(appearance.Preset),
        Cpu = appearance.Cpu,
        Gpu = appearance.Gpu,
        Memory = appearance.Memory,
        Disk = appearance.Disk,
        Battery = appearance.Battery,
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

        public string? DisplayDeviceName { get; init; }

        public IReadOnlyList<string>? ExcludedApps { get; init; }

        // Read by hand rather than deserialized into a typed block: one wrong member inside
        // it must cost that member, not every setting in the file.
        public JsonElement? Compact { get; init; }

        /// <summary>The colours, read the same way and for the same reason.</summary>
        public JsonElement? Appearance { get; init; }
    }

    /// <summary>The appearance block of the file on disk.</summary>
    /// <remarks>
    /// Colours are written in the canonical uppercase form, so a file saved after a pick reads
    /// the same way as one written by hand, and an absent reading is an absent member rather
    /// than a null.
    /// </remarks>
    private sealed record AppearanceDocument
    {
        public string? Preset { get; init; }

        public string? Cpu { get; init; }

        public string? Gpu { get; init; }

        public string? Memory { get; init; }

        public string? Disk { get; init; }

        public string? Battery { get; init; }
    }

    /// <summary>The compact block of the file on disk.</summary>
    /// <remarks>
    /// Written field by field so the file stays readable and the names are the ones
    /// <see cref="ParseCompact"/> looks for. An old file has no block at all, which is a
    /// normal file rather than a problem.
    /// </remarks>
    private sealed record CompactDocument
    {
        public string? Density { get; init; }

        public int VisibleItemCount { get; init; }

        public IReadOnlyList<string>? Order { get; init; }

        public IReadOnlyList<string>? EnabledItems { get; init; }

        public int PositionPercent { get; init; }

        public int HandleWidthDips { get; init; }

        public int HandleHeightDips { get; init; }

        public int RevealDelayMs { get; init; }

        public int AutoHideDelayMs { get; init; }

        public int CardCloseDelayMs { get; init; }

        public bool ShowHideButton { get; init; }
    }
}
