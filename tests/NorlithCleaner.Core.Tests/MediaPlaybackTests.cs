using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class MediaPlaybackTests
{
    [Theory]
    [InlineData("Playing", MediaPlayback.Playing)]
    [InlineData("Paused", MediaPlayback.Paused)]
    [InlineData("Closed", MediaPlayback.Closed)]
    [InlineData("None", MediaPlayback.None)]
    [InlineData("playing", MediaPlayback.Playing)]
    [InlineData("PAUSED", MediaPlayback.Paused)]
    [InlineData("closed", MediaPlayback.Closed)]
    [InlineData("Stopped", MediaPlayback.None)]
    [InlineData("Opening", MediaPlayback.None)]
    public void A_platform_status_maps_to_the_matching_state(string playbackStatus, MediaPlayback expected) =>
        Assert.Equal(expected, MediaPlaybackMapping.From(playbackStatus));

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData(" ")]
    [InlineData("Buffering")]
    [InlineData("PLAYING ")]
    public void An_unrecognised_status_is_no_session(string? playbackStatus) =>
        Assert.Equal(MediaPlayback.None, MediaPlaybackMapping.From(playbackStatus));
}
