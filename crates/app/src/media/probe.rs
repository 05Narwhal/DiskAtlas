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

//! What `ffprobe` says, parsed defensively. Its output is derived from a
//! hostile file: every number is clamped and every string is cut.

use anyhow::{Context as _, ensure};
use serde_json::Value;

/// Longest tag text kept, in characters.
const TAG_CHARS: usize = 300;

/// Largest picture edge believed.
const MAX_EDGE: u32 = 32_768;

/// Longest duration believed: a year.
const MAX_SECONDS: f64 = 31_536_000.0;

/// The first video stream.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    /// The stream's index in the file (what `-map 0:<index>` takes).
    pub index: u32,
    /// Codec short name ("h264").
    pub codec: String,
    /// Width of the picture as it is shown, in pixels: the coded width stretched by the sample
    /// aspect ratio, and swapped with the height for a stream turned a quarter (X9 item 13).
    pub width: u32,
    /// Height of the picture as it is shown, in pixels.
    pub height: u32,
    /// Frames per second, when it says (clamped to 1..=240).
    pub fps: Option<f64>,
}

/// The first audio stream.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    /// The stream's index in the file.
    pub index: u32,
    /// Codec short name ("aac").
    pub codec: String,
    /// Samples per second.
    pub sample_rate: Option<u32>,
    /// Channel count.
    pub channels: Option<u32>,
}

/// How a subtitle track is stored, which decides how it can be shown (X4 W13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleKind {
    /// Text ffmpeg can extract (SRT, ASS/SSA, WebVTT, mov_text): drawn by the player.
    Text,
    /// Pictures (PGS, VobSub, DVB): burned into the video by ffmpeg.
    Bitmap,
}

/// One subtitle track.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleInfo {
    /// The stream's index in the file.
    pub index: u32,
    /// Codec short name ("subrip", "ass", "hdmv_pgs_subtitle").
    pub codec: String,
    pub kind: SubtitleKind,
    /// The language tag the file gives ("eng").
    pub language: Option<String>,
    /// The track's title tag.
    pub title: Option<String>,
}

/// The kind of a subtitle codec, `None` for one that cannot be shown.
fn subtitle_kind(codec: &str) -> Option<SubtitleKind> {
    match codec {
        // Every text format ffmpeg can turn into SRT or ASS, whatever container holds it (MKV,
        // MP4/MOV `mov_text`, WebM WebVTT, AVI and TS carrying the older text formats).
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text" | "microdvd"
        | "subviewer" | "subviewer1" | "sami" | "realtext" | "jacosub" | "mpl2" | "pjs" | "stl"
        | "vplayer" | "ttml" | "arib_caption" => Some(SubtitleKind::Text),
        "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub" => {
            Some(SubtitleKind::Bitmap)
        }
        _ => None,
    }
}

/// Most subtitle tracks kept.
const MAX_SUBTITLES: usize = 32;

/// What is known about a media file. Every field can be missing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Probe {
    /// Container names ("mov,mp4,m4a,3gp,3g2,mj2").
    pub container: Option<String>,
    /// Length in seconds.
    pub duration: Option<f64>,
    /// Overall bit rate.
    pub bit_rate: Option<u64>,
    /// The first real video stream (not a cover picture).
    pub video: Option<VideoInfo>,
    /// The first audio stream.
    pub audio: Option<AudioInfo>,
    /// The subtitle tracks that can be shown, in file order.
    pub subtitles: Vec<SubtitleInfo>,
    /// True when a still picture is attached (album art).
    pub has_cover: bool,
    /// Title tag.
    pub title: Option<String>,
    /// Artist tag.
    pub artist: Option<String>,
    /// Album tag.
    pub album: Option<String>,
}

fn text(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    let text: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(TAG_CHARS)
        .collect();
    (!text.is_empty()).then_some(text)
}

/// A number ffprobe wrote as a string or a number.
fn number(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    let n = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())?;
    n.is_finite().then_some(n)
}

/// "8:9" (or "8/9") as 8/9. `None` for "N/A", "0:1" and anything else unusable.
fn ratio(value: Option<&Value>) -> Option<f64> {
    let text = value?.as_str()?;
    let (n, d) = text.split_once([':', '/'])?;
    let (n, d): (f64, f64) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
    (n > 0.0 && d > 0.0)
        .then(|| n / d)
        .filter(|r| (0.05..=20.0).contains(r))
}

/// The turn a stream asks for, in degrees: the display matrix's `rotation` in the side data, or
/// the older `rotate` tag. Only a quarter turn matters for the shape.
fn quarter_turn(stream: &Value) -> bool {
    let from_side = stream
        .get("side_data_list")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(16)
        .find_map(|side| number(side.get("rotation")));
    let degrees = from_side.or_else(|| number(stream.get("tags").and_then(|t| t.get("rotate"))));
    degrees.is_some_and(|d| d.rem_euclid(180.0).round() == 90.0)
}

/// The size a picture is shown at: the coded `width` stretched by the sample aspect ratio `sar`
/// (anamorphic video), swapped with `height` when `turned` a quarter.
pub fn display_size(width: u32, height: u32, sar: Option<f64>, turned: bool) -> (u32, u32) {
    let stretched = match sar {
        Some(sar) if (sar - 1.0).abs() > 0.001 => {
            ((f64::from(width) * sar).round() as u32).clamp(1, MAX_EDGE)
        }
        _ => width,
    };
    if turned {
        (height, stretched)
    } else {
        (stretched, height)
    }
}

fn edge(value: Option<&Value>) -> Option<u32> {
    let n = number(value)?;
    (1.0..=f64::from(MAX_EDGE)).contains(&n).then_some(n as u32)
}

/// "30000/1001" as 29.97.
fn rate(value: Option<&Value>) -> Option<f64> {
    let text = value?.as_str()?;
    let (n, d) = text.split_once('/')?;
    let (n, d): (f64, f64) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
    (d > 0.0 && n > 0.0).then(|| (n / d).clamp(1.0, 240.0))
}

/// Tag lookup that does not care about case (`TITLE`, `title`).
fn tag(tags: Option<&Value>, name: &str) -> Option<String> {
    let map = tags?.as_object()?;
    map.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .and_then(|(_, value)| text(Some(value)))
}

/// Parses the JSON of `ffprobe -show_format -show_streams`.
pub fn parse(json: &[u8]) -> anyhow::Result<Probe> {
    let root: Value = serde_json::from_slice(json).context("ffprobe wrote something unreadable")?;
    let mut probe = Probe::default();
    let format = root.get("format");
    probe.container = text(format.and_then(|f| f.get("format_name")));
    probe.duration =
        number(format.and_then(|f| f.get("duration"))).filter(|d| (0.0..=MAX_SECONDS).contains(d));
    probe.bit_rate = number(format.and_then(|f| f.get("bit_rate")))
        .filter(|b| *b >= 0.0)
        .map(|b| b as u64);
    let format_tags = format.and_then(|f| f.get("tags"));
    let streams = root.get("streams").and_then(Value::as_array);
    for stream in streams.into_iter().flatten().take(64) {
        let kind = stream
            .get("codec_type")
            .and_then(Value::as_str)
            .unwrap_or("");
        let codec = text(stream.get("codec_name")).unwrap_or_default();
        // A stream index comes from the file's own table: believed only when it is small.
        let index = number(stream.get("index"))
            .filter(|i| (0.0..=1024.0).contains(i))
            .map_or(0, |i| i as u32);
        let attached = stream
            .get("disposition")
            .and_then(|d| d.get("attached_pic"))
            .and_then(Value::as_i64)
            == Some(1);
        match kind {
            "video" if attached => probe.has_cover = true,
            "video" if probe.video.is_none() => {
                if let (Some(width), Some(height)) =
                    (edge(stream.get("width")), edge(stream.get("height")))
                {
                    let (width, height) = display_size(
                        width,
                        height,
                        ratio(stream.get("sample_aspect_ratio")),
                        quarter_turn(stream),
                    );
                    probe.video = Some(VideoInfo {
                        index,
                        codec,
                        width,
                        height,
                        fps: rate(stream.get("avg_frame_rate"))
                            .or_else(|| rate(stream.get("r_frame_rate"))),
                    });
                }
            }
            "audio" if probe.audio.is_none() => {
                probe.audio = Some(AudioInfo {
                    index,
                    codec,
                    sample_rate: number(stream.get("sample_rate"))
                        .filter(|r| (1.0..=768_000.0).contains(r))
                        .map(|r| r as u32),
                    channels: number(stream.get("channels"))
                        .filter(|c| (1.0..=64.0).contains(c))
                        .map(|c| c as u32),
                });
            }
            "subtitle" if probe.subtitles.len() < MAX_SUBTITLES => {
                if let Some(kind) = subtitle_kind(&codec) {
                    probe.subtitles.push(SubtitleInfo {
                        index,
                        codec,
                        kind,
                        language: tag(stream.get("tags"), "language")
                            .filter(|l| !l.eq_ignore_ascii_case("und")),
                        title: tag(stream.get("tags"), "title"),
                    });
                }
            }
            _ => {}
        }
    }
    probe.title = tag(format_tags, "title");
    probe.artist = tag(format_tags, "artist");
    probe.album = tag(format_tags, "album");
    ensure!(
        probe.video.is_some() || probe.audio.is_some(),
        "This file has no picture or sound that ffmpeg can read."
    );
    Ok(probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_tracks_are_listed_with_how_they_show() {
        let probe = parse(
            br#"{"streams":[{"index":0,"codec_type":"video","codec_name":"h264","width":640,"height":360},
                {"index":2,"codec_type":"subtitle","codec_name":"subrip","tags":{"language":"eng","title":"Full"}},
                {"index":3,"codec_type":"subtitle","codec_name":"hdmv_pgs_subtitle","tags":{"language":"und"}},
                {"index":4,"codec_type":"subtitle","codec_name":"eia_608"},
                {"index":5,"codec_type":"subtitle","codec_name":"mov_text"},
                {"index":6,"codec_type":"subtitle","codec_name":"webvtt"},
                {"index":7,"codec_type":"subtitle","codec_name":"microdvd"}],"format":{}}"#,
        )
        .unwrap();
        assert_eq!(probe.subtitles.len(), 5);
        assert_eq!(probe.subtitles[0].kind, SubtitleKind::Text);
        assert_eq!(probe.subtitles[0].language.as_deref(), Some("eng"));
        assert_eq!(probe.subtitles[1].kind, SubtitleKind::Bitmap);
        assert_eq!(probe.subtitles[1].language, None);
        assert_eq!(probe.subtitles[1].index, 3);
    }

    #[test]
    fn a_video_with_sound_and_tags() {
        let json = br#"{"streams":[
            {"codec_type":"video","codec_name":"h264","width":1920,"height":1080,"avg_frame_rate":"30000/1001","disposition":{"attached_pic":0}},
            {"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}],
          "format":{"format_name":"mov,mp4","duration":"12.5","bit_rate":"4000000","tags":{"TITLE":"Clip","artist":"Me"}}}"#;
        let probe = parse(json).unwrap();
        let video = probe.video.unwrap();
        assert_eq!((video.width, video.height), (1920, 1080));
        assert_eq!(display_size(720, 576, Some(16.0 / 15.0), false), (768, 576));
        assert_eq!(display_size(1920, 1080, Some(1.0), true), (1080, 1920));
        assert_eq!(display_size(1920, 1080, None, false), (1920, 1080));
        assert_eq!(ratio(Some(&Value::from("N/A"))), None);
        assert_eq!(ratio(Some(&Value::from("0:1"))), None);
        let phone: Value = serde_json::from_str(
            r#"{"side_data_list":[{"side_data_type":"Display Matrix","rotation":-90}]}"#,
        )
        .unwrap();
        assert!(quarter_turn(&phone));
        let flipped: Value = serde_json::from_str(r#"{"tags":{"rotate":"180"}}"#).unwrap();
        assert!(!quarter_turn(&flipped));
        assert!((video.fps.unwrap() - 29.97).abs() < 0.01);
        assert_eq!(probe.audio.unwrap().sample_rate, Some(48000));
        assert_eq!(probe.duration, Some(12.5));
        assert_eq!(probe.title.as_deref(), Some("Clip"));
        assert_eq!(probe.artist.as_deref(), Some("Me"));
    }

    #[test]
    fn streams_are_found_by_their_index_in_the_file() {
        // An MKV with a cover first and the subtitle in between: the player maps by index.
        let json = br#"{"streams":[
            {"index":0,"codec_type":"video","codec_name":"mjpeg","width":600,"height":600,"disposition":{"attached_pic":1}},
            {"index":1,"codec_type":"video","codec_name":"hevc","width":3840,"height":2160,"avg_frame_rate":"24/1","disposition":{"attached_pic":0}},
            {"index":2,"codec_type":"subtitle","codec_name":"subrip"},
            {"index":3,"codec_type":"audio","codec_name":"eac3","sample_rate":"48000","channels":6},
            {"index":4,"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}],
          "format":{"format_name":"matroska,webm","duration":"60"}}"#;
        let probe = parse(json).unwrap();
        assert_eq!(probe.video.unwrap().index, 1);
        assert_eq!(probe.audio.unwrap().index, 3);
        // An absurd index is not believed.
        let hostile = br#"{"streams":[{"index":99999999999,"codec_type":"audio","codec_name":"aac"}],"format":{}}"#;
        assert_eq!(parse(hostile).unwrap().audio.unwrap().index, 0);
    }

    #[test]
    fn album_art_is_a_cover_not_a_video() {
        let json = br#"{"streams":[
            {"codec_type":"audio","codec_name":"mp3","sample_rate":"44100","channels":2},
            {"codec_type":"video","codec_name":"mjpeg","width":600,"height":600,"disposition":{"attached_pic":1}}],
          "format":{"duration":"200"}}"#;
        let probe = parse(json).unwrap();
        assert!(probe.video.is_none() && probe.has_cover && probe.audio.is_some());
    }

    #[test]
    fn hostile_output_is_clamped_or_refused() {
        assert!(parse(b"not json").is_err());
        assert!(parse(br#"{"streams":[],"format":{}}"#).is_err());
        let json = format!(
            r#"{{"streams":[{{"codec_type":"video","codec_name":"x","width":4000000000,"height":10,"avg_frame_rate":"1/0"}},
               {{"codec_type":"audio","codec_name":"y","sample_rate":"1e99","channels":-3}}],
              "format":{{"duration":"1e300","bit_rate":"-5","tags":{{"title":"{}"}}}}}}"#,
            "a\\u0007".repeat(5000)
        );
        let probe = parse(json.as_bytes()).unwrap();
        assert!(probe.video.is_none(), "an absurd width is not believed");
        assert!(probe.duration.is_none() && probe.bit_rate.is_none());
        let audio = probe.audio.unwrap();
        assert!(audio.sample_rate.is_none() && audio.channels.is_none());
        let title = probe.title.unwrap();
        assert_eq!(title.chars().count(), TAG_CHARS);
        assert!(!title.contains('\u{7}'));
    }
}
