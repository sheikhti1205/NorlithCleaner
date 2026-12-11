using System.Globalization;
using System.Reflection;
using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Diagnostics;

/// <summary>
/// Reads the machine and program facts a diagnostics report is made of.
/// </summary>
/// <remarks>
/// Only facts that describe the program and the operating system are read. The user name,
/// the computer name and the list of running programs are deliberately not collected,
/// because a report is meant to be safe to paste in public.
/// </remarks>
public static class DiagnosticsEnvironment
{
    /// <summary>The program version, without a source revision suffix.</summary>
    public static string AppVersion => TrimRevision(
        Assembly.GetEntryAssembly()?
            .GetCustomAttribute<AssemblyInformationalVersionAttribute>()?
            .InformationalVersion
        ?? Assembly.GetEntryAssembly()?.GetName().Version?.ToString()
        ?? "unknown");

    /// <summary>The operating system as it describes itself.</summary>
    public static string OperatingSystem => RuntimeInformation.OSDescription;

    /// <summary>The operating system build, which is what decides whether an API exists.</summary>
    public static string OperatingSystemVersion =>
        Environment.OSVersion.Version.ToString(4);

    /// <summary>The architecture this copy of the program runs on.</summary>
    public static string Architecture =>
        RuntimeInformation.ProcessArchitecture.ToString().ToLower(CultureInfo.InvariantCulture);

    /// <summary>The runtime the program is running on.</summary>
    public static string RuntimeVersion => RuntimeInformation.FrameworkDescription;

    private static string TrimRevision(string version)
    {
        var plus = version.IndexOf('+', StringComparison.Ordinal);

        return plus > 0 ? version[..plus] : version;
    }
}
