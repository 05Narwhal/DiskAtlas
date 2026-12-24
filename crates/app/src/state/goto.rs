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

//! Opening a host folder by path: for pinned folders and cloud places (`x1` 3.6).

use std::path::PathBuf;

use gpui::{App, Entity};

use crate::state::navigation::{Crumb, Location, Navigation};
use crate::state::path_input::{self, PathError, Place, Target};
use crate::state::sources::Sources;

/// Goes to the host folder `path`: inside the open place that holds it, else as a place of its
/// own. The walk runs off the UI thread; a folder that is gone leaves the view where it was.
pub fn go_to_host(
    sources: &Entity<Sources>,
    navigation: &Entity<Navigation>,
    path: PathBuf,
    cx: &mut App,
) {
    let planned = {
        let read = sources.read(cx);
        let places: Vec<Place> = read
            .items()
            .iter()
            .filter(|source| source.availability.is_browsable())
            .map(|source| Place {
                source: source.id,
                label: source.label.to_string(),
                root: read.host_root(source.id).map(PathBuf::from),
            })
            .collect();
        path_input::plan(&Target::Host(path.clone()), &places)
    };
    let planned = match planned {
        Ok(planned) => Some(planned),
        Err(PathError::NoPlace) => sources
            .update(cx, |sources, cx| sources.open_host_folder(path.clone(), cx))
            .map(|id| (id, Vec::new())),
        Err(_) => None,
    };
    let Some((source_id, names)) = planned else {
        tracing::warn!(path = %path.display(), "pinned folder is not in any place and cannot be opened");
        return;
    };
    let Some(source) = sources.read(cx).source(source_id) else {
        return;
    };
    let root = Location::root(source);
    let fs = source.fs.clone();
    let start = root.node();
    let walk = navigation.update(cx, |navigation, _| navigation.begin_walk());
    let navigation = navigation.clone();
    cx.spawn(async move |cx| {
        let walked = cx
            .background_executor()
            .spawn(async move {
                let mut crumbs = Vec::with_capacity(names.len());
                let mut dir = start;
                for name in names {
                    let node = fs.lookup(dir, &name).ok().flatten()?;
                    crumbs.push(Crumb {
                        node,
                        name: name.into(),
                    });
                    dir = node;
                }
                Some(crumbs)
            })
            .await;
        let location = walked.and_then(|walked| {
            let mut crumbs = root.crumbs().to_vec();
            crumbs.extend(walked);
            root.with_crumbs(crumbs)
        });
        if let Some(location) = location {
            // The latest request wins: a slow walk to Home must not take the view back from the
            // folder asked for after it.
            navigation
                .update(cx, |navigation, cx| {
                    if navigation.walk_is_current(walk) {
                        navigation.navigate(location, cx);
                    }
                })
                .ok();
        }
    })
    .detach();
}
