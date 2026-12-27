//! Audio and subtitle track state.

/// An available audio track on the current media.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrack {
    /// Backend-specific track id (used to select it).
    pub id: u32,
    /// Human readable track name.
    pub name: String,
    /// Optional BCP-47-ish language code, e.g. `en`, `es`.
    pub language: Option<String>,
    /// Whether this track is currently selected.
    pub selected: bool,
}

/// An available subtitle (text or SPU) track on the current media.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleTrack {
    /// Backend-specific track id (used to select it).
    pub id: u32,
    /// Human readable track name.
    pub name: String,
    /// Optional BCP-47-ish language code, e.g. `en`, `es`.
    pub language: Option<String>,
    /// Whether this track is currently selected.
    pub selected: bool,
}

/// The collection of audio and subtitle tracks reported by a backend.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackList {
    pub audio: Vec<AudioTrack>,
    pub subtitle: Vec<SubtitleTrack>,
    pub selected_audio: Option<u32>,
    pub selected_subtitle: Option<u32>,
}

impl TrackList {
    /// Look up an audio track by id.
    pub fn audio_by_id(&self, id: u32) -> Option<&AudioTrack> {
        self.audio.iter().find(|t| t.id == id)
    }

    /// Look up a subtitle track by id.
    pub fn subtitle_by_id(&self, id: u32) -> Option<&SubtitleTrack> {
        self.subtitle.iter().find(|t| t.id == id)
    }

    /// A short label for the currently selected audio track, or "None".
    pub fn audio_label(&self) -> String {
        match self.selected_audio.and_then(|id| self.audio_by_id(id)) {
            Some(t) => t.name.clone(),
            None => "None".to_string(),
        }
    }

    /// A short label for the currently selected subtitle track, or "Off".
    pub fn subtitle_label(&self) -> String {
        match self.selected_subtitle.and_then(|id| self.subtitle_by_id(id)) {
            Some(t) => t.name.clone(),
            None => "Off".to_string(),
        }
    }
}
