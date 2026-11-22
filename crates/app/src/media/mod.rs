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

//! Video and audio through the ffmpeg sidecar (X2 P3, spec §4.3, decision Y6).
//!
//! Everything here is blocking and runs on a background executor. The sidecar
//! is a pair of programs, `ffmpeg` and `ffprobe`, found beside the executable
//! or on `PATH`; nothing is linked. A missing sidecar is a value
//! ([`ffmpeg::get`] returns `None`), never an error dialog. Every child is
//! put in a job object ([`job`]) so it dies with the app, and every read from
//! one is capped and timed ([`ffmpeg::run_capped`]): a media file is hostile
//! input and ffprobe's output is derived from it.

pub mod extract;
pub mod ffmpeg;
pub mod job;
pub mod player;
pub mod probe;
pub mod subtitles;
