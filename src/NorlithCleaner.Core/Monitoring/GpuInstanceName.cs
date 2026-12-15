using System.Globalization;

namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// The identity encoded in a PDH GPU engine performance counter instance name.
/// </summary>
/// <remarks>
/// Windows names each GPU engine counter like
/// <c>pid_1234_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D</c>: the process,
/// the adapter's locally unique identifier split into two halves, the physical
/// adapter, the engine and the engine's type. Parsing is defensive because the text
/// comes from a driver, and a driver update may rename or reshape it without warning.
/// </remarks>
/// <param name="ProcessId">The process the counter belongs to.</param>
/// <param name="AdapterHigh">The high half of the adapter's locally unique identifier.</param>
/// <param name="AdapterLow">The low half of the adapter's locally unique identifier.</param>
/// <param name="PhysicalAdapter">The index of the physical adapter.</param>
/// <param name="Engine">The index of the engine on that adapter.</param>
/// <param name="EngineType">The engine type token, such as <c>3D</c>, <c>Copy</c> or <c>VideoDecode</c>, exactly as the driver spelled it.</param>
public readonly record struct GpuInstanceName(
    uint ProcessId,
    uint AdapterHigh,
    uint AdapterLow,
    uint PhysicalAdapter,
    uint Engine,
    string EngineType)
{
    /// <summary>
    /// The adapter's locally unique identifier as the adapter list spells it,
    /// for example <c>0x00000000_0x0000D3A0</c>.
    /// </summary>
    public string Luid =>
        "0x" + AdapterHigh.ToString("X8", CultureInfo.InvariantCulture)
        + "_0x" + AdapterLow.ToString("X8", CultureInfo.InvariantCulture);

    /// <summary>
    /// Parses one counter instance name.
    /// </summary>
    /// <remarks>
    /// The text is trimmed first and then read in order. Every part is required; the
    /// engine type is everything after <c>engtype_</c> and is kept verbatim, because
    /// new engine types appear without this program changing. A malformed name is
    /// reported as a plain failure rather than an exception, and no partially filled
    /// name is ever produced.
    /// </remarks>
    /// <param name="instance">The instance name to parse, or <see langword="null"/>.</param>
    /// <param name="name">The parsed name when this method returns <see langword="true"/>; otherwise the default value.</param>
    /// <returns><see langword="true"/> when every part was present and well formed.</returns>
    public static bool TryParse(string? instance, out GpuInstanceName name)
    {
        name = default;

        if (instance is null)
        {
            return false;
        }

        var text = instance.Trim();
        if (text.Length == 0)
        {
            return false;
        }

        var cursor = 0;

        if (!TryConsume(text, ref cursor, "pid_")
            || !TryReadDecimal(text, ref cursor, out var processId)
            || !TryConsume(text, ref cursor, "_luid_0x")
            || !TryReadHex(text, ref cursor, out var adapterHigh)
            || !TryConsume(text, ref cursor, "_0x")
            || !TryReadHex(text, ref cursor, out var adapterLow)
            || !TryConsume(text, ref cursor, "_phys_")
            || !TryReadDecimal(text, ref cursor, out var physicalAdapter)
            || !TryConsume(text, ref cursor, "_eng_")
            || !TryReadDecimal(text, ref cursor, out var engine)
            || !TryConsume(text, ref cursor, "_engtype_"))
        {
            return false;
        }

        var engineType = text[cursor..];
        if (engineType.Length == 0)
        {
            return false;
        }

        name = new GpuInstanceName(processId, adapterHigh, adapterLow, physicalAdapter, engine, engineType);
        return true;
    }

    private static bool TryConsume(string text, ref int cursor, string prefix)
    {
        if (!text.AsSpan(cursor).StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
        {
            return false;
        }

        cursor += prefix.Length;
        return true;
    }

    private static bool TryReadDecimal(string text, ref int cursor, out uint value)
    {
        value = 0u;

        var start = cursor;
        while (cursor < text.Length && char.IsAsciiDigit(text[cursor]))
        {
            cursor++;
        }

        var length = cursor - start;
        if (length is 0 or > 10)
        {
            return false;
        }

        return uint.TryParse(
            text.AsSpan(start, length),
            NumberStyles.None,
            CultureInfo.InvariantCulture,
            out value);
    }

    private static bool TryReadHex(string text, ref int cursor, out uint value)
    {
        value = 0u;

        var start = cursor;
        while (cursor < text.Length && char.IsAsciiHexDigit(text[cursor]))
        {
            cursor++;
        }

        var length = cursor - start;
        if (length is 0 or > 8)
        {
            return false;
        }

        return uint.TryParse(
            text.AsSpan(start, length),
            NumberStyles.HexNumber,
            CultureInfo.InvariantCulture,
            out value);
    }
}
