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

//! The 3D helper process: `disk-atlas --model-helper [--software]` (Y5 S2).
//!
//! The app never touches the graphics card for a model. This process does, so a driver crash, a
//! device reset or a hang there ends this process and nothing else: the app shows "Preview
//! stopped" and can start another one. It reads [`wire::Request`]s from standard input, draws
//! with [`super::render`] and writes each frame into the mapped file the request names.
//!
//! A debug build reads `DISK_ATLAS_MODEL_HELPER_FAULT` (`panic`, `abort`, `lost`, `hang`) and
//! causes that fault on the first frame, to test the app's side without hurting a real card.

use std::ffi::OsString;
use std::io::{BufReader, BufWriter, Write};

use super::shm::Frames;
use super::wire::{self, FailKind, Reply, Request};
use super::{Failure, Scene};

/// The flag that makes the executable this helper.
pub const FLAG: &str = "--model-helper";
/// Use only the software adapter.
pub const SOFTWARE_FLAG: &str = "--software";

/// Whether `args` ask for the helper.
pub fn wanted(args: &[OsString]) -> bool {
    args.iter().any(|arg| arg == FLAG)
}

/// Runs the helper to the end of its input; the process exit code.
pub fn run(args: &[OsString]) -> i32 {
    if args.iter().any(|arg| arg == SOFTWARE_FLAG) {
        super::use_software(true);
    }
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut output = BufWriter::new(std::io::stdout().lock());
    let hello = Reply::Hello {
        version: wire::VERSION,
    };
    if hello.write(&mut output).is_err() || output.flush().is_err() {
        return 1;
    }
    let mut scene: Option<Scene> = None;
    let mut frames: Option<Frames> = None;
    let fault = fault_from_env();
    let mut faulted = false;
    loop {
        let request = match Request::read(&mut input) {
            Ok(request) => request,
            // The app went away (or sent rubbish): nothing left to serve.
            Err(_) => return 0,
        };
        let reply = match request {
            Request::Quit => return 0,
            Request::Scene(bytes) => {
                frames = None;
                match wire::decode_scene(&bytes) {
                    Err(error) => Reply::Failed {
                        kind: FailKind::Other,
                        text: error.to_string(),
                    },
                    Ok(decoded) => match Scene::upload(&decoded.levels, &decoded.textures) {
                        Ok(uploaded) => {
                            let levels = uploaded.level_count() as u32;
                            scene = Some(uploaded);
                            Reply::SceneReady { levels }
                        }
                        Err(failure) => failed(&failure),
                    },
                }
            }
            Request::Render(request) => {
                if let Some(fault) = fault.filter(|_| !faulted) {
                    faulted = true;
                    cause(fault);
                }
                draw(&mut scene, &mut frames, &request)
            }
        };
        let end = matches!(
            &reply,
            Reply::Failed {
                kind: FailKind::Lost | FailKind::Timeout,
                ..
            }
        );
        if reply.write(&mut output).is_err() || output.flush().is_err() {
            return 1;
        }
        if end {
            // A lost or stuck device is not trusted again: the app starts a software helper.
            return 3;
        }
    }
}

fn failed(failure: &Failure) -> Reply {
    Reply::Failed {
        kind: match failure {
            Failure::Lost(_) => FailKind::Lost,
            Failure::Timeout => FailKind::Timeout,
            Failure::Other(_) => FailKind::Other,
        },
        text: failure.to_string(),
    }
}

fn draw(
    scene: &mut Option<Scene>,
    frames: &mut Option<Frames>,
    request: &wire::RenderRequest,
) -> Reply {
    let other = |text: &str| Reply::Failed {
        kind: FailKind::Other,
        text: text.to_string(),
    };
    let Some(scene) = scene.as_mut() else {
        return other("There is no model to draw.");
    };
    let Ok(len) = wire::check_size(request.width, request.height) else {
        return other("The picture has a bad size.");
    };
    let path = std::path::Path::new(&request.frame_path);
    if frames
        .as_ref()
        .is_none_or(|f| f.path() != path || f.len() < len)
    {
        match Frames::open(path, len) {
            Ok(opened) => *frames = Some(opened),
            Err(_) => return other("The picture's file could not be opened."),
        }
    }
    let Some(out) = frames.as_mut().and_then(|f| f.write(len)) else {
        return other("The picture does not fit its file.");
    };
    match super::render(
        scene,
        request.level as usize,
        &request.camera,
        request.width,
        request.height,
        request.wireframe,
        request.color,
        out,
    ) {
        Ok(gpu_ms) => Reply::Frame {
            width: request.width,
            height: request.height,
            gpu_ms,
        },
        Err(failure) => failed(&failure),
    }
}

/// A fault a debug build can be asked to cause.
#[derive(Clone, Copy)]
enum Fault {
    Panic,
    Abort,
    Lost,
    Hang,
}

fn fault_from_env() -> Option<Fault> {
    if !cfg!(debug_assertions) {
        return None;
    }
    match std::env::var("DISK_ATLAS_MODEL_HELPER_FAULT")
        .ok()?
        .as_str()
    {
        "panic" => Some(Fault::Panic),
        "abort" => Some(Fault::Abort),
        "lost" => Some(Fault::Lost),
        "hang" => Some(Fault::Hang),
        _ => None,
    }
}

/// Causes `fault`: the helper dies or hangs; `Lost` is reported through the normal reply path
/// by returning (the frame then fails as a lost device).
fn cause(fault: Fault) {
    match fault {
        Fault::Panic => panic!("model helper: fault injected"),
        Fault::Abort => std::process::abort(),
        Fault::Hang => loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        },
        Fault::Lost => {
            let mut out = std::io::stdout().lock();
            Reply::Failed {
                kind: FailKind::Lost,
                text: "fault injected".into(),
            }
            .write(&mut out)
            .ok();
            out.flush().ok();
            std::process::exit(3);
        }
    }
}
