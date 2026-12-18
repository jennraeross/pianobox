use std::time::Duration;

use anyhow::{Result, anyhow};
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};

use crate::control::{Playback, PlaybackState, Track};

/// A playback action requested by an OS media key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
}

impl MediaCommand {
    /// Map an OS media control event to a helper command.
    /// Returns `None` for events that pianobar cannot do.
    pub fn from_event(event: &MediaControlEvent) -> Option<Self> {
        match event {
            MediaControlEvent::Play => Some(MediaCommand::Play),
            MediaControlEvent::Pause | MediaControlEvent::Stop => Some(MediaCommand::Pause),
            MediaControlEvent::Toggle => Some(MediaCommand::Toggle),
            MediaControlEvent::Next => Some(MediaCommand::Next),
            // pianobar has no previous-track control command.
            MediaControlEvent::Previous => None,
            _ => None,
        }
    }
}

/// OS media keys and now-playing info.
/// Uses MPRIS on Linux, the MediaPlayer framework on macOS, and Windows media
/// controls on Windows.
pub struct MediaKeys {
    controls: MediaControls,
}

#[cfg(target_os = "windows")]
pub fn hwnd_from_raw_handle(
    handle: raw_window_handle::RawWindowHandle,
) -> Option<*mut std::ffi::c_void> {
    match handle {
        raw_window_handle::RawWindowHandle::Win32(handle) => {
            Some(handle.hwnd.get() as *mut std::ffi::c_void)
        }
        _ => None,
    }
}

impl MediaKeys {
    /// Register media keys. Each key press calls `on_command`.
    #[cfg(not(target_os = "windows"))]
    pub fn start<F>(on_command: F) -> Result<Self>
    where
        F: Fn(MediaCommand) + Send + 'static,
    {
        Self::start_with_hwnd(None, on_command)
    }

    /// Register Windows media keys for the app window. Each key press calls
    /// `on_command`.
    #[cfg(target_os = "windows")]
    pub fn start<F>(hwnd: *mut std::ffi::c_void, on_command: F) -> Result<Self>
    where
        F: Fn(MediaCommand) + Send + 'static,
    {
        Self::start_with_hwnd(Some(hwnd), on_command)
    }

    fn start_with_hwnd<F>(hwnd: Option<*mut std::ffi::c_void>, on_command: F) -> Result<Self>
    where
        F: Fn(MediaCommand) + Send + 'static,
    {
        let config = PlatformConfig {
            dbus_name: "pianobox",
            display_name: "Pianobox",
            hwnd,
        };
        let mut controls = MediaControls::new(config)
            .map_err(|error| anyhow!("cannot start media keys: {error}"))?;
        controls
            .attach(move |event| {
                if let Some(command) = MediaCommand::from_event(&event) {
                    on_command(command);
                }
            })
            .map_err(|error| anyhow!("cannot attach media keys: {error}"))?;
        Ok(Self { controls })
    }

    /// Publish the current track to the OS now-playing display.
    pub fn set_track(&mut self, track: &Track) {
        let cover_url = if track.cover_art.is_empty() {
            None
        } else {
            Some(track.cover_art.as_str())
        };
        let duration = if track.duration > 0 {
            Some(Duration::from_secs(track.duration as u64))
        } else {
            None
        };
        let _ = self.controls.set_metadata(MediaMetadata {
            title: Some(&track.title),
            artist: Some(&track.artist),
            album: Some(&track.album),
            cover_url,
            duration,
        });
    }

    /// Publish the current playback state and position.
    pub fn set_playback(&mut self, playback: &Playback) {
        let _ = self.controls.set_playback(to_media_playback(playback));
    }
}

/// Convert protocol playback data for the OS media controls.
pub fn to_media_playback(playback: &Playback) -> MediaPlayback {
    let elapsed = playback.elapsed.max(0) as u64;
    let progress = Some(MediaPosition(Duration::from_secs(elapsed)));
    match playback.state {
        PlaybackState::Stopped => MediaPlayback::Stopped,
        PlaybackState::Paused => MediaPlayback::Paused { progress },
        PlaybackState::Playing | PlaybackState::Loading => MediaPlayback::Playing { progress },
        PlaybackState::Unknown => {
            if playback.paused {
                MediaPlayback::Paused { progress }
            } else {
                MediaPlayback::Playing { progress }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_media_key_events() {
        assert_eq!(
            MediaCommand::from_event(&MediaControlEvent::Play),
            Some(MediaCommand::Play)
        );
        assert_eq!(
            MediaCommand::from_event(&MediaControlEvent::Pause),
            Some(MediaCommand::Pause)
        );
        assert_eq!(
            MediaCommand::from_event(&MediaControlEvent::Stop),
            Some(MediaCommand::Pause)
        );
        assert_eq!(
            MediaCommand::from_event(&MediaControlEvent::Toggle),
            Some(MediaCommand::Toggle)
        );
        assert_eq!(
            MediaCommand::from_event(&MediaControlEvent::Next),
            Some(MediaCommand::Next)
        );
        assert_eq!(MediaCommand::from_event(&MediaControlEvent::Previous), None);
        assert_eq!(
            MediaCommand::from_event(&MediaControlEvent::SetVolume(0.5)),
            None
        );
    }

    #[test]
    fn maps_playback_state() {
        let playback = Playback {
            state: PlaybackState::Playing,
            paused: false,
            elapsed: 42,
            duration: 200,
            volume: 0,
        };
        assert_eq!(
            to_media_playback(&playback),
            MediaPlayback::Playing {
                progress: Some(MediaPosition(Duration::from_secs(42)))
            }
        );
        let paused = Playback {
            state: PlaybackState::Paused,
            paused: true,
            ..playback
        };
        assert_eq!(
            to_media_playback(&paused),
            MediaPlayback::Paused {
                progress: Some(MediaPosition(Duration::from_secs(42)))
            }
        );
        let stopped = Playback {
            state: PlaybackState::Stopped,
            paused: true,
            elapsed: 0,
            duration: 0,
            volume: 0,
        };
        assert_eq!(to_media_playback(&stopped), MediaPlayback::Stopped);
    }
}
