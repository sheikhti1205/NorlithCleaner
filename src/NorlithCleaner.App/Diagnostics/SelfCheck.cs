using System.Globalization;
using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;

namespace NorlithCleaner.Diagnostics;

/// <summary>
/// Shows every page of the window and writes an image of it.
/// </summary>
/// <remarks>
/// <para>
/// This exists because a build machine can compile a window it has never shown. The XAML can
/// parse, every resource key can resolve, and the first person to see the result is the one
/// who installs it. Running the published program with <c>--self-check &lt;folder&gt;</c>
/// puts each page on screen, renders it, and leaves three pictures behind that can be looked
/// at without trusting a log line.
/// </para>
/// <para>
/// The image is taken after the navigation has settled, because the pages arrive with an
/// entrance transition and a picture of the first frame of an animation shows a page that is
/// half way in. Nothing here changes a setting, runs a memory operation or talks to the
/// network.
/// </para>
/// </remarks>
internal static class SelfCheck
{
    /// <summary>The switch that asks for this run.</summary>
    public const string Argument = "--self-check";

    /// <summary>The file the result is written to inside the folder.</summary>
    public const string SummaryFileName = "summary.txt";

    /// <summary>How long a page has to appear before the run calls it a failure.</summary>
    private static readonly TimeSpan PageTimeout = TimeSpan.FromSeconds(15);

    /// <summary>Stops the sampler after this many distinct colours have been seen.</summary>
    private const int ColourCap = 512;

    /// <summary>Reads the folder from a command line, or null when the switch is absent.</summary>
    /// <param name="arguments">The process's arguments, as the runtime reports them.</param>
    public static string? FolderFrom(string[] arguments)
    {
        ArgumentNullException.ThrowIfNull(arguments);

        for (var index = 0; index < arguments.Length - 1; index++)
        {
            if (string.Equals(arguments[index], Argument, StringComparison.Ordinal)
                && !string.IsNullOrWhiteSpace(arguments[index + 1]))
            {
                return arguments[index + 1];
            }
        }

        return null;
    }

    /// <summary>
    /// Walks the window's navigation, renders each page, and writes the images and a summary.
    /// </summary>
    /// <param name="navigation">The window's navigation view, which holds the pages.</param>
    /// <param name="folder">Where the images and the summary are written.</param>
    /// <returns>Zero when every page rendered and looked like a page.</returns>
    public static async Task<int> RunAsync(NavigationView navigation, string folder)
    {
        ArgumentNullException.ThrowIfNull(navigation);
        ArgumentException.ThrowIfNullOrWhiteSpace(folder);

        Directory.CreateDirectory(folder);

        var summary = new StringBuilder();
        var failures = 0;

        summary.AppendLine("Norlith Cleaner self-check");
        summary.AppendLine(
            "Generated: " + DateTimeOffset.Now.ToString("yyyy-MM-dd HH:mm:ss zzz", CultureInfo.InvariantCulture));

        foreach (var item in navigation.MenuItems.OfType<NavigationViewItem>())
        {
            var name = item.Tag as string ?? "page";

            try
            {
                navigation.SelectedItem = item;
                await WaitForPageAsync(navigation, MainWindow.PageFor(item.Tag as string));

                var path = Path.Combine(folder, name + ".png");
                var rendered = await RenderAsync(navigation, path);

                summary.AppendLine(
                    "page=" + name
                    + " width=" + rendered.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + rendered.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + rendered.Colours.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + rendered.Bytes.ToString(CultureInfo.InvariantCulture));

                // A page is a window of controls: text, borders, a background, a selection
                // indicator. A handful of shades means a blank rectangle, which is a window
                // that rendered nothing rather than a page that looks wrong.
                if (rendered.Width < 600 || rendered.Height < 400 || rendered.Colours < 8)
                {
                    summary.AppendLine(
                        "problem=" + name + " rendered only " + rendered.Colours.ToString(CultureInfo.InvariantCulture)
                        + " colours at " + rendered.Width.ToString(CultureInfo.InvariantCulture) + "x"
                        + rendered.Height.ToString(CultureInfo.InvariantCulture));
                    failures++;
                }
            }
            catch (Exception exception) when (exception is not OutOfMemoryException)
            {
                summary.AppendLine("problem=" + name + " " + exception.GetType().Name + ": " + exception.Message);
                failures++;
            }
        }

        summary.AppendLine("result=" + (failures == 0 ? "ok" : failures + " page(s) failed"));

        await File.WriteAllTextAsync(Path.Combine(folder, SummaryFileName), summary.ToString());

        return failures == 0 ? 0 : 2;
    }

    /// <summary>
    /// Waits until the named page is the one in the frame, loaded and given a size.
    /// </summary>
    /// <remarks>
    /// Rendering a page that has not been measured produces a zero-sized image, and rendering
    /// one that is still arriving produces the animation. Both are caught here rather than
    /// turned into an image that has to be interpreted.
    /// </remarks>
    private static async Task WaitForPageAsync(NavigationView navigation, Type pageType)
    {
        var deadline = DateTime.UtcNow + PageTimeout;

        while (DateTime.UtcNow < deadline)
        {
            if (navigation.Content is Frame frame
                && frame.CurrentSourcePageType == pageType
                && frame.Content is FrameworkElement page
                && page.IsLoaded
                && page.ActualWidth > 0
                && page.ActualHeight > 0)
            {
                // The entrance transition is still running at this point. A short settle is
                // what makes the picture the page rather than the movement into it.
                await Task.Delay(600);
                return;
            }

            await Task.Delay(100);
        }

        throw new TimeoutException(pageType.Name + " did not appear in the window.");
    }

    /// <summary>Renders an element to a PNG file and reports what the image contains.</summary>
    private static async Task<Rendered> RenderAsync(FrameworkElement element, string path)
    {
        var bitmap = new RenderTargetBitmap();
        await bitmap.RenderAsync(element);

        if (bitmap.PixelWidth == 0 || bitmap.PixelHeight == 0)
        {
            throw new InvalidOperationException("The render produced no pixels.");
        }

        var buffer = await bitmap.GetPixelsAsync();
        var pixels = new byte[checked((int)buffer.Length)];

        using (var reader = DataReader.FromBuffer(buffer))
        {
            reader.ReadBytes(pixels);
        }

        var bytes = await EncodePngAsync(bitmap.PixelWidth, bitmap.PixelHeight, pixels);
        await File.WriteAllBytesAsync(path, bytes);

        return new Rendered(bitmap.PixelWidth, bitmap.PixelHeight, CountColours(pixels), bytes.LongLength);
    }

    /// <summary>Encodes raw BGRA pixels as a PNG and returns the file's bytes.</summary>
    private static async Task<byte[]> EncodePngAsync(int width, int height, byte[] pixels)
    {
        using var stream = new InMemoryRandomAccessStream();

        var encoder = await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId, stream);
        encoder.SetPixelData(
            BitmapPixelFormat.Bgra8,
            BitmapAlphaMode.Premultiplied,
            (uint)width,
            (uint)height,
            96,
            96,
            pixels);
        await encoder.FlushAsync();

        var size = checked((int)stream.Size);
        var bytes = new byte[size];

        using (var reader = new DataReader(stream.GetInputStreamAt(0)))
        {
            await reader.LoadAsync((uint)size);
            reader.ReadBytes(bytes);
        }

        return bytes;
    }

    /// <summary>Counts distinct colours in a sample of the pixels.</summary>
    /// <remarks>
    /// Every sixteenth pixel is enough to tell a page from a blank rectangle, and the count
    /// stops early so a photograph-like image cannot cost anything.
    /// </remarks>
    private static int CountColours(byte[] pixels)
    {
        var seen = new HashSet<uint>();

        for (var offset = 0; offset + 3 < pixels.Length; offset += 4 * 16)
        {
            var colour = (uint)(pixels[offset]
                | (pixels[offset + 1] << 8)
                | (pixels[offset + 2] << 16)
                | (pixels[offset + 3] << 24));

            _ = seen.Add(colour);

            if (seen.Count >= ColourCap)
            {
                break;
            }
        }

        return seen.Count;
    }

    /// <summary>What one rendered page measured.</summary>
    private readonly record struct Rendered(int Width, int Height, int Colours, long Bytes);
}
