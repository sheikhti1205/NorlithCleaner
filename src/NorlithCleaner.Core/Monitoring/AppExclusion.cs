namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Decides whether a process is one the person asked the rail to leave alone.
/// </summary>
/// <remarks>
/// <para>
/// The comparison is case-insensitive and ignores a trailing <c>.exe</c> on either side,
/// because the list is typed by hand while the process name arrives from Windows with its
/// extension attached.
/// </para>
/// <para>
/// It never throws. A missing process name, a missing or empty list, and a blank entry are
/// all simply not a match, so a half-filled settings field cannot take the monitor down.
/// </para>
/// </remarks>
public static class AppExclusion
{
    private const string Extension = ".exe";

    /// <summary>
    /// Whether <paramref name="processName"/> is one of the names in <paramref name="excluded"/>.
    /// </summary>
    /// <param name="processName">The process name to test, with or without <c>.exe</c>.</param>
    /// <param name="excluded">
    /// The names the person listed. It may be null, empty, or hold blank entries; none of
    /// those is a match.
    /// </param>
    /// <returns>True when one listed name is the same name.</returns>
    public static bool Matches(string? processName, IReadOnlyList<string> excluded)
    {
        if (excluded is null || excluded.Count == 0)
        {
            return false;
        }

        if (string.IsNullOrWhiteSpace(processName))
        {
            return false;
        }

        var candidate = WithoutExtension(processName);

        // A name made of nothing but the extension has no stem to compare, so it matches
        // nothing rather than everything else that is equally empty once trimmed.
        if (candidate.Length == 0)
        {
            return false;
        }

        foreach (var entry in excluded)
        {
            if (string.IsNullOrWhiteSpace(entry))
            {
                continue;
            }

            var listed = WithoutExtension(entry);

            if (string.Equals(candidate, listed, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    private static string WithoutExtension(string name)
    {
        var trimmed = name.Trim();

        return trimmed.EndsWith(Extension, StringComparison.OrdinalIgnoreCase)
            ? trimmed[..(trimmed.Length - Extension.Length)]
            : trimmed;
    }
}
