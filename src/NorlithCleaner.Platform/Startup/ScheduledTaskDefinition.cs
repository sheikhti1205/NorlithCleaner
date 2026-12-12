using System.Text;
using System.Xml;

namespace NorlithCleaner.Platform.Startup;

/// <summary>
/// Writes the Task Scheduler definition used for starting at sign-in.
/// </summary>
/// <remarks>
/// <para>
/// The file is written through <see cref="XmlWriter"/> rather than by building a string, so
/// a path containing an ampersand or a quote is escaped once by the writer instead of being
/// remembered at every concatenation.
/// </para>
/// <para>
/// Task Scheduler reads this file as UTF-16, so the declaration and the byte order mark have
/// to agree with the encoding actually written. Getting that wrong is the usual reason
/// <c>schtasks</c> rejects a definition that looks correct.
/// </para>
/// </remarks>
public static class ScheduledTaskDefinition
{
    /// <summary>The Task Scheduler namespace this schema version uses.</summary>
    public const string Namespace = "http://schemas.microsoft.com/windows/2004/02/mit/task";

    /// <summary>
    /// The argument the sign-in task passes, so a launch can tell it was not a person.
    /// </summary>
    /// <remarks>
    /// At sign-in the program starts with the rail and the tray and no main window, which is
    /// a different shape from a launch by hand. Passing the reason as an argument keeps that
    /// decision out of heuristics such as "no one has touched the mouse yet".
    /// </remarks>
    public const string LogonArgument = "/logon";

    /// <summary>
    /// Writes the definition for a sign-in trigger that runs the program as the user, with
    /// the highest privileges the user has.
    /// </summary>
    /// <param name="stream">Destination for the UTF-16 document.</param>
    /// <param name="executablePath">Full path of the program to start.</param>
    /// <param name="userId">Account to run as, in <c>DOMAIN\user</c> form.</param>
    public static void Write(Stream stream, string executablePath, string userId)
    {
        ArgumentNullException.ThrowIfNull(stream);
        ArgumentException.ThrowIfNullOrWhiteSpace(executablePath);
        ArgumentException.ThrowIfNullOrWhiteSpace(userId);

        var settings = new XmlWriterSettings
        {
            Encoding = new UnicodeEncoding(bigEndian: false, byteOrderMark: true),
            Indent = true,
            IndentChars = "  ",
            NewLineChars = "\r\n",
        };

        using var writer = XmlWriter.Create(stream, settings);
        {
            writer.WriteStartDocument();
            writer.WriteStartElement("Task", Namespace);
            writer.WriteAttributeString("version", "1.2");

            writer.WriteStartElement("RegistrationInfo", Namespace);
            writer.WriteElementString(
                "Description",
                Namespace,
                "Starts Norlith Cleaner when this account signs in.");
            writer.WriteEndElement();

            writer.WriteStartElement("Triggers", Namespace);
            writer.WriteStartElement("LogonTrigger", Namespace);
            writer.WriteElementString("Enabled", Namespace, "true");
            writer.WriteElementString("UserId", Namespace, userId);
            writer.WriteEndElement();
            writer.WriteEndElement();

            writer.WriteStartElement("Principals", Namespace);
            writer.WriteStartElement("Principal", Namespace);
            writer.WriteAttributeString("id", "Author");
            writer.WriteElementString("UserId", Namespace, userId);
            writer.WriteElementString("LogonType", Namespace, "InteractiveToken");
            writer.WriteElementString("RunLevel", Namespace, "HighestAvailable");
            writer.WriteEndElement();
            writer.WriteEndElement();

            writer.WriteStartElement("Settings", Namespace);

            // IgnoreNew, not Parallel: a second copy would run the same operations against
            // the same memory at the same time.
            writer.WriteElementString("MultipleInstancesPolicy", Namespace, "IgnoreNew");
            writer.WriteElementString("DisallowStartIfOnBatteries", Namespace, "false");
            writer.WriteElementString("StopIfGoingOnBatteries", Namespace, "false");
            writer.WriteElementString("AllowHardTerminate", Namespace, "true");
            writer.WriteElementString("StartWhenAvailable", Namespace, "false");
            writer.WriteElementString("RunOnlyIfNetworkAvailable", Namespace, "false");

            writer.WriteStartElement("IdleSettings", Namespace);
            writer.WriteElementString("StopOnIdleEnd", Namespace, "false");
            writer.WriteElementString("RestartOnIdle", Namespace, "false");
            writer.WriteEndElement();

            writer.WriteElementString("AllowStartOnDemand", Namespace, "true");
            writer.WriteElementString("Enabled", Namespace, "true");
            writer.WriteElementString("Hidden", Namespace, "false");
            writer.WriteElementString("RunOnlyIfIdle", Namespace, "false");
            writer.WriteElementString("WakeToRun", Namespace, "false");

            // PT0S is "no limit". A program the user is working in must not be stopped by
            // the scheduler after three days, which is the default.
            writer.WriteElementString("ExecutionTimeLimit", Namespace, "PT0S");
            writer.WriteElementString("Priority", Namespace, "7");
            writer.WriteEndElement();

            writer.WriteStartElement("Actions", Namespace);
            writer.WriteAttributeString("Context", "Author");
            writer.WriteStartElement("Exec", Namespace);
            writer.WriteElementString("Command", Namespace, executablePath);

            // The argument says the launch came from the sign-in trigger. Without it the
            // program cannot tell a person starting it from the task starting it, and would
            // open the main window at every sign-in.
            writer.WriteElementString("Arguments", Namespace, LogonArgument);
            writer.WriteEndElement();
            writer.WriteEndElement();

            writer.WriteEndElement();
            writer.WriteEndDocument();
        }
    }
}
