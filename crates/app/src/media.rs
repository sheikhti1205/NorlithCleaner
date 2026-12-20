//! Live media session for the rail's music panel, through the Windows System
//! Media Transport Controls session manager.

use windows::Foundation::{AsyncStatus, IAsyncOperation, TimeSpan};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};

use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

/// What the music panel shows for the active media session.
#[derive(Clone, PartialEq, Default)]
pub struct MediaInfo {
    pub has_session: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String,
    pub playing: bool,
    pub position: f32,
    pub has_timeline: bool,
    pub elapsed: String,
    pub total: String,
}

impl MediaInfo {
    /// Whether the rail should show the music disc: there is a real session
    /// with either playback running or actual track metadata to display.
    pub fn has_rail_media(&self) -> bool {
        self.has_session
            && (self.playing
                || !self.title.trim().is_empty()
                || !self.artist.trim().is_empty()
                || !self.album.trim().is_empty())
    }
}

/// Holds the session manager and the last sampled media state.
pub struct Media {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
    info: MediaInfo,
}

impl Media {
    pub fn new() -> Media {
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .ok()
            .and_then(|operation| wait(operation).ok());
        Media {
            manager,
            info: MediaInfo::default(),
        }
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn session(&self) -> Option<GlobalSystemMediaTransportControlsSession> {
        self.manager
            .as_ref()
            .and_then(|manager| manager.GetCurrentSession().ok())
    }

    /// Resamples the active session's title, artist, state and timeline.
    /// Returns whether the panel has anything new to draw.
    pub fn refresh(&mut self) -> bool {
        let previous = self.info.clone();
        let mut info = MediaInfo::default();
        if let Some(session) = self.session() {
            info.has_session = true;
            if let Ok(properties) = session.TryGetMediaPropertiesAsync().and_then(wait) {
                info.title = text(properties.Title());
                info.artist = text(properties.Artist());
                info.album = text(properties.AlbumTitle());
            }
            let status = session
                .GetPlaybackInfo()
                .ok()
                .and_then(|playback| playback.PlaybackStatus().ok())
                .unwrap_or(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed);
            info.playing =
                status.0 == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing.0;
            info.app = friendly_app(&text(session.SourceAppUserModelId()));
            if let Ok(timeline) = session.GetTimelineProperties() {
                let position = timeline.Position().map(ticks).unwrap_or(0);
                let end = timeline.EndTime().map(ticks).unwrap_or(0);
                if end > 0 {
                    let position = position.clamp(0, end) as f64 / 10_000_000.0;
                    let end_seconds = end as f64 / 10_000_000.0;
                    info.position = (position / end_seconds).clamp(0.0, 1.0) as f32;
                    info.has_timeline = true;
                    info.elapsed = format_time(position);
                    info.total = format_time(end_seconds);
                }
            }
        }
        self.info = info;
        self.info != previous
    }

    pub fn toggle_play_pause(&mut self) {
        if let Some(session) = self.session() {
            let _ = session.TryTogglePlayPauseAsync().and_then(wait);
        }
        let _ = self.refresh();
    }

    pub fn next(&mut self) {
        if let Some(session) = self.session() {
            let _ = session.TrySkipNextAsync().and_then(wait);
        }
        let _ = self.refresh();
    }

    pub fn previous(&mut self) {
        if let Some(session) = self.session() {
            let _ = session.TrySkipPreviousAsync().and_then(wait);
        }
        let _ = self.refresh();
    }
}

fn wait<T: windows::core::RuntimeType>(operation: IAsyncOperation<T>) -> windows::core::Result<T> {
    loop {
        let status = operation.Status()?;
        if status == AsyncStatus::Completed {
            return operation.GetResults();
        }
        if status != AsyncStatus::Started {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn ticks(time: TimeSpan) -> i64 {
    if std::mem::size_of::<TimeSpan>() == 8 {
        unsafe { std::mem::transmute_copy(&time) }
    } else {
        0
    }
}

fn text(value: windows::core::Result<windows::core::HSTRING>) -> String {
    value
        .map(|text| String::from_utf16_lossy(&text))
        .unwrap_or_default()
}

/// Turns a source app user model id such as `Spotify.exe` or
/// `Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic` into a short,
/// recognisable provider name for the music panel branding.
fn friendly_app(app_id: &str) -> String {
    let lower = app_id.to_ascii_lowercase();
    let known = [
        ("spotify", "Spotify"),
        ("applemusic", "Apple Music"),
        ("apple music", "Apple Music"),
        ("youtube", "YouTube Music"),
        ("msedge", "Edge"),
        ("microsoftedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vivaldi", "Vivaldi"),
        ("vlc", "VLC"),
        ("wmplayer", "Media Player"),
        ("windows media player", "Media Player"),
        ("zunemusic", "Media Player"),
        ("groove", "Media Player"),
        ("amazon", "Amazon Music"),
        ("deezer", "Deezer"),
        ("tidal", "Tidal"),
        ("foobar", "foobar2000"),
        ("musicbee", "MusicBee"),
        ("itunes", "iTunes"),
        ("aimp", "AIMP"),
        ("audacity", "Audacity"),
        ("mpv", "mpv"),
    ];
    for (needle, label) in known {
        if lower.contains(needle) {
            return label.to_string();
        }
    }
    let tail = app_id
        .rsplit(['!', '\\', '/'])
        .next()
        .unwrap_or(app_id)
        .trim();
    let tail = tail.strip_suffix(".exe").unwrap_or(tail);
    let mut name = tail.to_string();
    if name.chars().count() > 18 {
        name = name.chars().take(17).collect();
        name.push('\u{2026}');
    }
    if name.is_empty() {
        "Media".to_string()
    } else {
        name
    }
}
fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_ids_map_to_real_short_names() {
        assert_eq!(friendly_app("Spotify.exe"), "Spotify");
        assert_eq!(
            friendly_app("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
            "Spotify"
        );
        assert_eq!(
            friendly_app("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"),
            "Media Player"
        );
        assert_eq!(
            friendly_app("Microsoft.MicrosoftEdge_8wekyb3d8bbwe!MicrosoftEdge"),
            "Edge"
        );
        assert_eq!(friendly_app("Chrome"), "Chrome");
        assert_eq!(friendly_app("vlc.exe"), "VLC");
        assert_eq!(
            friendly_app("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"),
            "Apple Music"
        );
        assert_eq!(
            friendly_app("SomeLongMediaApplicationName.exe"),
            "SomeLongMediaAppl\u{2026}"
        );
        assert_eq!(friendly_app(""), "Media");
    }

    #[test]
    fn rail_media_requires_a_session_with_playing_or_real_metadata() {
        let mut info = MediaInfo::default();
        assert!(!info.has_rail_media());
        info.has_session = true;
        assert!(!info.has_rail_media());
        info.playing = true;
        assert!(info.has_rail_media());
        info.playing = false;
        info.title = "Track".to_string();
        assert!(info.has_rail_media());
    }
}
