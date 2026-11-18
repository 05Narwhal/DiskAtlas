// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! Video and audio (X2 P3, spec §4.3): probes the file with the ffmpeg
//! sidecar and takes a poster frame (or the album cover). The player in
//! Quick Look starts from this; the pane shows the poster and the duration.
//!
//! ffmpeg reads a real file, so a file inside a disk or an image is first
//! copied to the bounded extraction cache (`media::extract`).

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Context as _;
use disk_atlas_lib::io::block::BlockSource;
use image::{ImageFormat, ImageReader, Limits};

use super::{Content, ImagePreview, PreviewProvider, Sniff, Subject, pictures};
use crate::media::probe::Probe;
use crate::media::{extract, ffmpeg};

/// Widest poster asked of ffmpeg.
const POSTER_WIDTH: u32 = 1280;

/// Video container extensions.
const VIDEO: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "m2ts", "mts",
    "3gp", "ogv", "vob",
];

/// Audio extensions.
const AUDIO: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "aif", "aiff", "wma", "mka",
];

/// What kind of player the file gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    /// Picture and sound.
    Video,
    /// Sound, with a cover when it has one.
    Audio,
}

impl MediaKind {
    /// The kind a file name says, by extension.
    pub fn of_name(name: &str) -> Option<Self> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        if VIDEO.contains(&ext.as_str()) {
            Some(Self::Video)
        } else if AUDIO.contains(&ext.as_str()) {
            Some(Self::Audio)
        } else {
            None
        }
    }
}

/// A probed media file.
#[derive(Clone)]
pub struct MediaPreview {
    /// Video or audio.
    pub kind: MediaKind,
    /// The file ffmpeg reads: the host file itself, or the staged copy.
    pub path: Option<Arc<PathBuf>>,
    /// What ffprobe said. `None` when ffmpeg is missing or could not read it.
    pub probe: Option<Arc<Probe>>,
    /// A frame at 10% (video) or the cover (audio).
    pub poster: Option<ImagePreview>,
    /// False when the ffmpeg sidecar is not installed.
    pub sidecar: bool,
}

impl MediaPreview {
    pub(super) fn cost(&self) -> u64 {
        self.poster.as_ref().map_or(0, ImagePreview::cost)
    }

    /// The facts for Properties' Media section and the Quick Look caption, label and value. This is
    /// the provider function X2 asks L5's `MetaProvider` to call; empty when nothing is known.
    pub fn facts(&self) -> Vec<(&'static str, String)> {
        self.probe.as_deref().map(facts_of).unwrap_or_default()
    }
}

/// The facts of one probe, worded for people (Properties' Media section and Quick Look).
pub fn facts_of(probe: &Probe) -> Vec<(&'static str, String)> {
    {
        let mut out = Vec::new();
        for (label, value) in [
            ("Title", probe.title.clone()),
            ("Artist", probe.artist.clone()),
            ("Album", probe.album.clone()),
            ("Duration", probe.duration.map(clock_text)),
        ] {
            out.extend(value.map(|value| (label, value)));
        }
        if let Some(video) = &probe.video {
            let mut text = format!(
                "{}, {}×{}",
                video.codec.to_uppercase(),
                video.width,
                video.height
            );
            if let Some(fps) = video.fps {
                text.push_str(&format!(", {} fps", (fps * 100.0).round() / 100.0));
            }
            out.push(("Video", text));
        }
        if let Some(audio) = &probe.audio {
            let mut text = audio.codec.to_uppercase();
            if let Some(rate) = audio.sample_rate {
                text.push_str(&format!(", {} kHz", f64::from(rate) / 1000.0));
            }
            match audio.channels {
                Some(1) => text.push_str(", mono"),
                Some(2) => text.push_str(", stereo"),
                Some(n) => text.push_str(&format!(", {n} channels")),
                None => {}
            }
            out.push(("Audio", text));
        }
        if let Some(bits) = probe.bit_rate.filter(|b| *b > 0) {
            out.push(("Bit rate", format!("{} kbit/s", bits / 1000)));
        }
        out
    }
}

/// `seconds` as "m:ss" or "h:mm:ss".
pub fn clock_text(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Decodes a poster JPEG with limits: ffmpeg already scaled it, but its bytes
/// are still read as if they were hostile.
fn decode_poster(bytes: &[u8]) -> anyhow::Result<ImagePreview> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().context("the poster frame is unreadable")?;
    pictures::finish(image, 1)
}

/// Previews video and audio by extension.
pub struct MediaProvider;

impl PreviewProvider for MediaProvider {
    fn name(&self) -> &'static str {
        "media"
    }

    fn accepts(&self, subject: &Subject, sniff: &Sniff) -> bool {
        sniff.len > 0 && MediaKind::of_name(&subject.name).is_some()
    }

    fn load(
        &self,
        subject: &Subject,
        _sniff: &Sniff,
        source: &dyn BlockSource,
        cancel: &AtomicBool,
    ) -> anyhow::Result<Option<Content>> {
        let Some(kind) = MediaKind::of_name(&subject.name) else {
            return Ok(None);
        };
        let Some(tools) = ffmpeg::get() else {
            // No ffmpeg: the shell's thumbnail of a host file is still a picture to show.
            let poster = subject
                .host_path
                .as_deref()
                .filter(|path| path.is_file())
                .and_then(|path| crate::platform::shell::thumbnail(path, POSTER_WIDTH))
                .and_then(|found| pictures::finish(image::DynamicImage::ImageRgba8(found), 1).ok());
            return Ok(Some(Content::Media(MediaPreview {
                kind,
                path: None,
                probe: None,
                poster,
                sidecar: false,
            })));
        };
        let path = match subject.host_path.as_ref().filter(|p| p.is_file()) {
            Some(path) => path.clone(),
            None => match extract::stage(source, &subject.name, cancel)? {
                Some(path) => path,
                None => return Ok(None),
            },
        };
        let probe = tools.probe(&path, Some(cancel)).map_err(|error| {
            tracing::debug!(%error, "media: probe failed");
            anyhow::anyhow!("ffmpeg could not read this file.")
        })?;
        let poster = if probe.video.is_some() || probe.has_cover {
            let at = probe.duration.map_or(0.0, |d| d * 0.1);
            let cover = probe.video.is_none();
            tools
                .poster(&path, at, POSTER_WIDTH, cover, Some(cancel))
                .and_then(|bytes| decode_poster(&bytes))
                .map_err(|error| tracing::debug!(%error, "media: no poster"))
                .ok()
        } else {
            None
        };
        Ok(Some(Content::Media(MediaPreview {
            kind,
            path: Some(Arc::new(path)),
            probe: Some(Arc::new(probe)),
            poster,
            sidecar: true,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_the_extension() {
        assert_eq!(MediaKind::of_name("a.MP4"), Some(MediaKind::Video));
        assert_eq!(MediaKind::of_name("a.flac"), Some(MediaKind::Audio));
        assert_eq!(MediaKind::of_name("a.txt"), None);
        assert_eq!(MediaKind::of_name("mp4"), None);
    }

    #[test]
    fn clocks_read_naturally_and_survive_nonsense() {
        assert_eq!(clock_text(0.0), "0:00");
        assert_eq!(clock_text(184.9), "3:04");
        assert_eq!(clock_text(3723.0), "1:02:03");
        assert_eq!(clock_text(f64::NAN), "0:00");
        assert_eq!(clock_text(-5.0), "0:00");
    }

    #[test]
    fn facts_are_worded_for_people() {
        let probe = crate::media::probe::parse(
            br#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1280,"height":720,"avg_frame_rate":"25/1"},
                 {"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}],
                 "format":{"duration":"65","bit_rate":"2000000"}}"#,
        )
        .unwrap();
        let media = MediaPreview {
            kind: MediaKind::Video,
            path: None,
            probe: Some(Arc::new(probe)),
            poster: None,
            sidecar: true,
        };
        let facts = media.facts();
        assert!(facts.contains(&("Duration", "1:05".to_owned())));
        assert!(facts.contains(&("Video", "H264, 1280×720, 25 fps".to_owned())));
        assert!(facts.contains(&("Audio", "AAC, 48 kHz, stereo".to_owned())));
        assert!(facts.contains(&("Bit rate", "2000 kbit/s".to_owned())));
    }

    #[test]
    fn a_junk_poster_is_an_error_not_a_panic() {
        assert!(decode_poster(b"\xff\xd8\xff\xe0 nonsense").is_err());
        assert!(decode_poster(&[]).is_err());
    }
}
