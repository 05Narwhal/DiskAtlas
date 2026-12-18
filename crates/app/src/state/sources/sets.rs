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

//! Multi-device sets (Y5 V1): the members found on the listed disks and images, put together into
//! one disk per set. A set is listed like any disk, under a made-up path (`layer://md/<id>`) that
//! is never opened; its volumes mount on the assembled bytes. Members are never mounted on their
//! own and nothing on a set is offered writing.
//!
//! [`Sources::reassemble`] runs after every change of the disk list. Grouping is pure and runs on
//! the UI thread; assembling and mounting run on the background executor, and a result for a set
//! whose members have changed since is dropped.

use std::collections::HashMap;

use disk_atlas_lib::layer::{self, LayerKind, Member, SetKey, SetState, SetVolume};

use super::*;

/// A set of this many layers on top of each other (MD on MD on MD) is the last that is put
/// together; a stack deeper than that is either a loop or a mistake.
const MAX_DEPTH: u8 = 3;

/// A member and the bytes it lies on.
pub(super) type MemberAt = (Member, Arc<dyn BlockSource>);

/// What a listed set disk was built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSet {
    /// Which set.
    pub key: SetKey,
    /// How complete it is.
    pub state: SetState,
    /// Members there and in step.
    pub present: u32,
    /// Members the set has.
    pub slots: u32,
    /// What it was built from; it is built again when this changes.
    pub(super) signature: String,
    /// The disks its members are on.
    pub(super) origins: Vec<DiskId>,
    /// How many layers of sets lie under it, counting itself.
    pub(super) depth: u8,
}

/// One set the listed members ask for.
pub(super) struct Wanted {
    pub(super) key: SetKey,
    pub(super) group: SourceGroup,
    pub(super) signature: String,
    pub(super) origins: Vec<DiskId>,
    pub(super) depth: u8,
    pub(super) members: Vec<MemberAt>,
}

/// The sets the members on `disks` ask for, in the order their first member is listed.
pub(super) fn wanted_sets(members: &HashMap<DiskId, Vec<MemberAt>>, disks: &[Disk]) -> Vec<Wanted> {
    let mut wanted: Vec<Wanted> = Vec::new();
    let mut prints: Vec<Vec<String>> = Vec::new();
    for disk in disks {
        let depth = disk.set.as_ref().map_or(0, |set| set.depth);
        if depth >= MAX_DEPTH {
            continue;
        }
        for (member, source) in members.get(&disk.id).into_iter().flatten() {
            // A physical volume that names no group makes no set.
            let Some(key) = member.key() else { continue };
            let print = format!("{}|{}", disk.path.display(), member.fingerprint());
            let at = wanted
                .iter()
                .position(|set| set.key == key)
                .unwrap_or_else(|| {
                    wanted.push(Wanted {
                        key: key.clone(),
                        group: SourceGroup::DiskImages,
                        signature: String::new(),
                        origins: Vec::new(),
                        depth: 0,
                        members: Vec::new(),
                    });
                    prints.push(Vec::new());
                    wanted.len().saturating_sub(1)
                });
            let (Some(set), Some(print_list)) = (wanted.get_mut(at), prints.get_mut(at)) else {
                continue;
            };
            // A set with one member on a physical disk is listed with the disks.
            if disk.group == SourceGroup::Disks {
                set.group = SourceGroup::Disks;
            }
            if !set.origins.contains(&disk.id) {
                set.origins.push(disk.id);
            }
            set.depth = set.depth.max(depth.saturating_add(1));
            set.members.push((member.clone(), Arc::clone(source)));
            print_list.push(print);
        }
    }
    for (set, mut print_list) in wanted.iter_mut().zip(prints) {
        print_list.sort_unstable();
        set.signature = print_list.join("\n");
    }
    wanted
}

/// What the sidebar calls a set: `data (RAID 1)`, with `degraded` when members are missing.
pub(super) fn set_label(name: &str, level: &str, state: &SetState) -> String {
    let degraded = matches!(state, SetState::Degraded);
    match (name.is_empty(), degraded) {
        (false, false) => format!("{name} ({level})"),
        (false, true) => format!("{name} ({level}, degraded)"),
        (true, false) => level.to_owned(),
        (true, true) => format!("{level} (degraded)"),
    }
}

/// What a member partition says in place of its files.
pub(super) fn member_text(member: &Member) -> String {
    let name = member.set_name();
    if let Member::Lvm(pv) = member {
        return if !pv.vg_uuid.is_empty() {
            format!(
                "Part of the volume group \u{201c}{name}\u{201d}. Its files are under that group."
            )
        } else if pv.damage.is_some() {
            "An LVM physical volume whose metadata is damaged.".to_owned()
        } else if pv.copies == 0 {
            "An LVM physical volume that keeps no copy of its group\u{2019}s metadata.".to_owned()
        } else {
            "An LVM physical volume that is in no volume group.".to_owned()
        };
    }
    let set = if name.is_empty() {
        format!("a {} set", member.level())
    } else {
        format!("the {} set \u{201c}{name}\u{201d}", member.level())
    };
    format!("Part of {set}. Its files are under that set.")
}

/// The line under a set that is not complete.
pub(super) fn missing_text(set: &DiskSet) -> Option<String> {
    let missing = set.slots.saturating_sub(set.present);
    (missing > 0).then(|| {
        format!(
            "{missing} of {} {} missing",
            set.slots,
            if set.slots == 1 { "member" } else { "members" }
        )
    })
}

/// Puts a set together and works out what it holds. Blocking.
pub(super) fn scan_set(wanted: &Wanted) -> (PreparedDisk, DiskSet) {
    let path = PathBuf::from(format!(
        "layer://{}/{}",
        wanted.key.kind.slug(),
        wanted.key.id
    ));
    let (name, level, state, present, slots, source, volumes) =
        match layer::assemble(&wanted.members) {
            Ok(set) => (
                set.name,
                set.level,
                set.state,
                set.present,
                set.slots,
                set.source,
                set.volumes,
            ),
            Err(error) => {
                let level = wanted.members.first().map_or("RAID", |(m, _)| m.level());
                (
                    String::new(),
                    level,
                    SetState::Unreadable(error.to_string()),
                    0,
                    0,
                    None,
                    Vec::new(),
                )
            }
        };
    let label = set_label(&name, level, &state);
    let size = source.as_ref().map_or(0, |source| source.len());
    let found = Found::plain(wanted.group, label, path, size);
    let prepared = match (source, &state) {
        (Some(source), _) => prepare(found, Ok(source)),
        (None, SetState::Unreadable(why)) => prepare(
            found,
            Err(Availability::Failed(
                format!("This set cannot be read: {why}.").into(),
            )),
        ),
        (None, _) if wanted.key.kind == LayerKind::Lvm => prepare_volumes(found, volumes),
        (None, _) => prepare(
            found,
            Err(Availability::Failed("This set cannot be read.".into())),
        ),
    };
    let set = DiskSet {
        key: wanted.key.clone(),
        state,
        present,
        slots,
        signature: wanted.signature.clone(),
        origins: wanted.origins.clone(),
        depth: wanted.depth,
    };
    (prepared, set)
}

/// Lists the named volumes of a set (LVM) as the volumes of its disk. Each is laid out and
/// mounted on its own bytes, then placed after the one before it: two volumes of a disk must not
/// share a place, or they would be taken for one partition. Blocking.
fn prepare_volumes(mut found: Found, volumes: Vec<SetVolume>) -> PreparedDisk {
    let mut rows = Vec::new();
    let mut members = Vec::new();
    let mut base = 0u64;
    for volume in volumes {
        let mut own = match &volume.source {
            Some(source) => {
                let layout = lay_out(source, &volume.name, true);
                members.extend(members_of(source, &layout.volumes));
                let partitioned = layout.scheme.is_some();
                match layout.failure {
                    Some(failure) => vec![unmounted(&volume, failure)],
                    None => {
                        let mut mounted: Vec<PreparedVolume> = layout
                            .volumes
                            .into_iter()
                            .flat_map(|plan| mount_volume(source, plan))
                            .collect();
                        // The volume goes by its name in the group, not by the filesystem's:
                        // that is what tells a group's volumes apart.
                        if partitioned {
                            for row in &mut mounted {
                                row.plan.label = format!("{}: {}", volume.name, row.plan.label);
                            }
                        } else if let [row] = mounted.as_mut_slice() {
                            row.plan.label.clone_from(&volume.name);
                        }
                        mounted
                    }
                }
            }
            None => {
                let why = volume
                    .unavailable
                    .as_deref()
                    .unwrap_or("its disks are missing");
                let why = why
                    .strip_prefix(&format!("{}: ", volume.name))
                    .unwrap_or(why);
                vec![unmounted(
                    &volume,
                    Availability::Failed(format!("This volume cannot be read: {why}.").into()),
                )]
            }
        };
        for row in &mut own {
            row.plan.start = row.plan.start.saturating_add(base);
        }
        rows.append(&mut own);
        base = base.saturating_add(volume.len);
    }
    found.size = base;
    let whole = rows
        .is_empty()
        .then(|| Availability::Failed("This volume group holds no volumes.".into()));
    PreparedDisk {
        found,
        scheme: None,
        volumes: rows,
        whole,
        members,
    }
}

/// The row of a volume that has nothing to mount.
fn unmounted(volume: &SetVolume, availability: Availability) -> PreparedVolume {
    PreparedVolume {
        plan: VolumePlan {
            label: volume.name.clone(),
            start: 0,
            len: volume.len,
            format: LayerKind::Lvm.member_format(),
            content: Content::Unknown,
            system: None,
            member: None,
        },
        fs: None,
        availability,
        trash: Vec::new(),
        role: None,
        locked: None,
        through: None,
    }
}

impl Sources {
    /// Brings the set disks in line with the members on the listed disks. Waits for the first
    /// scan to finish, so a set does not appear degraded while its other disks are being read.
    pub(super) fn reassemble(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        let mut removed: Vec<SourceId> = Vec::new();
        let wanted = loop {
            let disks = &self.disks;
            self.members
                .retain(|id, _| disks.iter().any(|disk| disk.id == *id));
            let wanted = wanted_sets(&self.members, &self.disks);
            // A set whose members are all gone, or that used a disk that is gone, goes now: it
            // must not hold that disk open while a new one is put together.
            let stale = self.disks.iter().position(|disk| {
                disk.set.as_ref().is_some_and(|set| {
                    !wanted.iter().any(|w| w.key == set.key)
                        || set
                            .origins
                            .iter()
                            .any(|id| !self.disks.iter().any(|d| d.id == *id))
                })
            });
            let Some(at) = stale else { break wanted };
            if let Some(set) = self.disks.get(at).and_then(|disk| disk.set.as_ref()) {
                self.set_requests.remove(&set.key);
            }
            removed.extend(self.remove_disk_at(at));
        };
        self.set_requests
            .retain(|key, _| wanted.iter().any(|w| w.key == *key));
        if !removed.is_empty() {
            cx.emit(SourcesEvent::Removed(removed));
            cx.emit(SourcesEvent::Changed);
            cx.notify();
        }
        for wanted in wanted {
            let listed = self
                .disks
                .iter()
                .filter_map(|disk| disk.set.as_ref())
                .find(|set| set.key == wanted.key)
                .map(|set| set.signature.as_str());
            if listed == Some(wanted.signature.as_str()) {
                // Whatever is still being built for this set is out of date.
                self.set_requests
                    .insert(wanted.key.clone(), wanted.signature.clone());
                continue;
            }
            if self.set_requests.get(&wanted.key) == Some(&wanted.signature) {
                continue;
            }
            self.set_requests
                .insert(wanted.key.clone(), wanted.signature.clone());
            cx.spawn(async move |this, cx| {
                let key = wanted.key.clone();
                let signature = wanted.signature.clone();
                let Some(prepared) = cx
                    .background_executor()
                    .spawn_caught("set assembly", async move { scan_set(&wanted) })
                    .await
                else {
                    return;
                };
                this.update(cx, |this, cx| {
                    if this.set_requests.get(&key) == Some(&signature) {
                        this.show_set(prepared, cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Lists a newly built set, in place of the one it replaces.
    fn show_set(&mut self, (prepared, set): (PreparedDisk, DiskSet), cx: &mut Context<Self>) {
        let at = self
            .disks
            .iter()
            .position(|disk| disk.set.as_ref().is_some_and(|have| have.key == set.key));
        let old = at.map(|at| self.remove_disk_at(at));
        let new = self.add_disk_as(prepared, Some(set), cx);
        if let Some(old) = old {
            cx.emit(SourcesEvent::Replaced { old, new });
        }
        cx.emit(SourcesEvent::Changed);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
