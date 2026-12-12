using Microsoft.Win32;
using NorlithCleaner.Core.Import;

namespace NorlithCleaner.Platform.Import;

/// <summary>
/// Reads the settings of Windows Memory Cleaner from the registry, where that program keeps
/// them.
/// </summary>
/// <remarks>
/// The key is under <c>HKEY_LOCAL_MACHINE</c> and is read-only here, which needs no
/// elevation. Nothing in the other program's key is changed, deleted or written to: the
/// import copies values into this program's own settings file and leaves the original alone,
/// so the other program keeps working if the user still wants it.
/// </remarks>
public sealed class RegistryLegacySettingsSource : ILegacySettingsSource
{
    /// <summary>The key Windows Memory Cleaner writes its settings to.</summary>
    public const string SettingsKeyPath = @"SOFTWARE\WinMemoryCleaner";

    private readonly string _keyPath;

    /// <summary>Reads from the other program's usual key.</summary>
    public RegistryLegacySettingsSource()
        : this(SettingsKeyPath)
    {
    }

    /// <summary>Reads from a named key, for a test or a copy.</summary>
    /// <param name="keyPath">Path under <c>HKEY_LOCAL_MACHINE</c>.</param>
    public RegistryLegacySettingsSource(string keyPath)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(keyPath);

        _keyPath = keyPath;
    }

    /// <inheritdoc />
    public bool Exists
    {
        get
        {
            try
            {
                using var key = Registry.LocalMachine.OpenSubKey(_keyPath);

                return key is not null;
            }
            catch (Exception exception) when (exception is System.Security.SecurityException or UnauthorizedAccessException)
            {
                // A key that exists but cannot be read is treated as one that is not there,
                // the same as the value read below: an import that cannot see it has nothing
                // to offer, and this property is read from a handler that must not throw.
                return false;
            }
        }
    }

    /// <inheritdoc />
    public bool TryGetValue(string name, out object? value)
    {
        value = null;

        if (string.IsNullOrWhiteSpace(name))
        {
            return false;
        }

        try
        {
            using var key = Registry.LocalMachine.OpenSubKey(_keyPath);

            value = key?.GetValue(name);
        }
        catch (Exception exception) when (exception is System.Security.SecurityException or UnauthorizedAccessException)
        {
            // A key that exists but cannot be read is treated as a key that is not there:
            // an import that cannot see the values has nothing to offer.
            return false;
        }

        return value is not null;
    }
}
