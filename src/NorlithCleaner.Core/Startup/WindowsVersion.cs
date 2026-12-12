namespace NorlithCleaner.Core.Startup;

/// <summary>The Windows releases this program supports.</summary>
/// <remarks>
/// The build number is the deciding fact, not the marketing version: Windows 11 starts at
/// build 22000, and a build below it lacks the behaviour this program was built and checked
/// against. The check lives in the core rather than next to the manifest so a test can ask
/// it directly, without a machine to run on.
/// </remarks>
public static class WindowsVersion
{
    /// <summary>The build number of the first Windows 11 release.</summary>
    public const int MinimumBuild = 22000;

    /// <summary>Whether a Windows build number is one this program supports.</summary>
    /// <param name="build">The build number, as <see cref="Environment.OSVersion"/> reports it.</param>
    /// <returns>Whether the program will start on that build.</returns>
    public static bool IsSupported(int build) => build >= MinimumBuild;
}
