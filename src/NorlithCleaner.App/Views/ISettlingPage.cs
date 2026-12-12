namespace NorlithCleaner.Views;

/// <summary>
/// A page that is still doing something after it has loaded, so a caller that must see the page
/// finished can wait for it.
/// </summary>
/// <remarks>
/// The self-check pictures a page as soon as it is loaded and measured. A page that reads the
/// machine when it opens fills its controls after that point, so a picture taken immediately
/// shows a state line that is still arriving — and a run that closes the window before the read
/// finishes proves nothing about what the page does with the answer. A page with such work says
/// so here and the self-check waits.
/// </remarks>
internal interface ISettlingPage
{
    /// <summary>The page's own work, completed when the page has nothing left to show.</summary>
    Task Settled { get; }
}
