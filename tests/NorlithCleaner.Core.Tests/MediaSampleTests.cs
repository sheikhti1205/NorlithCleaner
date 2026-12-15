using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class MediaSampleTests
{
    [Fact]
    public void Absent_has_no_session() =>
        Assert.False(MediaSample.Absent.HasSession);

    [Fact]
    public void Absent_reports_no_playback_state() =>
        Assert.Equal(MediaPlayback.None, MediaSample.Absent.State);

    [Fact]
    public void Absent_carries_no_metadata()
    {
        var sample = MediaSample.Absent;

        Assert.Null(sample.Title);
        Assert.Null(sample.Artist);
        Assert.Null(sample.AlbumTitle);
        Assert.Null(sample.Position);
        Assert.Null(sample.Duration);
        Assert.Null(sample.Artwork);
    }

    [Fact]
    public void Absent_was_captured_at_the_unix_epoch() =>
        Assert.Equal(DateTimeOffset.UnixEpoch, MediaSample.Absent.CapturedAt);

    [Fact]
    public void Absent_equals_a_hand_built_empty_sample() =>
        Assert.Equal(
            new MediaSample(
                HasSession: false,
                Title: null,
                Artist: null,
                AlbumTitle: null,
                State: MediaPlayback.None,
                Position: null,
                Duration: null,
                Artwork: null,
                CapturedAt: DateTimeOffset.UnixEpoch),
            MediaSample.Absent);

    [Fact]
    public void A_sample_with_a_session_keeps_what_it_was_given()
    {
        var captured = new DateTimeOffset(2026, 12, 13, 9, 30, 0, TimeSpan.FromHours(6));
        var artwork = new byte[] { 1, 2, 3 };

        var sample = new MediaSample(
            HasSession: true,
            Title: "Track",
            Artist: "Artist",
            AlbumTitle: "Album",
            State: MediaPlayback.Playing,
            Position: TimeSpan.FromSeconds(30),
            Duration: TimeSpan.FromMinutes(3),
            Artwork: artwork,
            CapturedAt: captured);

        Assert.True(sample.HasSession);
        Assert.Equal("Track", sample.Title);
        Assert.Equal("Artist", sample.Artist);
        Assert.Equal("Album", sample.AlbumTitle);
        Assert.Equal(MediaPlayback.Playing, sample.State);
        Assert.Equal(TimeSpan.FromSeconds(30), sample.Position);
        Assert.Equal(TimeSpan.FromMinutes(3), sample.Duration);
        Assert.Same(artwork, sample.Artwork);
        Assert.Equal(captured, sample.CapturedAt);
    }

    [Fact]
    public void Two_samples_of_the_same_silent_session_are_equal()
    {
        var captured = DateTimeOffset.UnixEpoch.AddMinutes(5);

        Assert.Equal(
            new MediaSample(false, null, null, null, MediaPlayback.Closed, null, null, null, captured),
            new MediaSample(false, null, null, null, MediaPlayback.Closed, null, null, null, captured));
    }
}
