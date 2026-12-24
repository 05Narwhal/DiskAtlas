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
//! own.
//!
//! A Fusion Drive's set lists the volumes its container reader mounted (Y5 W4). It is read only.
//!
//! Writing: a linear or striped volume of an LVM group, and a simple, spanned or striped volume of
//! a Dynamic Disk group, whose members are disk images is written through (Y5 V2, W4).
//! [`write_in`] says which rows may be, and [`SetTarget`] opens their bytes again from the images.
//!
//! [`Sources::reassemble`] runs after every change of the disk list. Grouping is pure and runs on
//! the UI thread; assembling and mounting run on the background executor, and a result for a set
//! whose members have changed since is dropped.

use std::collections::HashMap;

use disk_atlas_lib::fs::rebuild::RebuildFormat;
use disk_atlas_lib::fs::writable::{image_write_check, image_write_note, open_image_writable};
use disk_atlas_lib::io::block::{BlockTarget, WritableSlice};
use disk_atlas_lib::layer::{self, LayerKind, Member, SetKey, SetState, SetVolume};

use super::*;

/// A set of this many layers on top of each other (MD on MD on MD) is the last that is put
/// together; a stack deeper than that is either a loop or a mistake.
const MAX_DEPTH: u8 = 3;

/// A member, the bytes it lies on and where those start on its disk.
pub(super) type MemberAt = (Member, Arc<dyn BlockSource>, u64);

/// Where one member of a set lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SetPart {
    pub(super) path: PathBuf,
    pub(super) group: SourceGroup,
    pub(super) start: u64,
    pub(super) len: u64,
    /// The member lies inside LUKS: these bytes are the container, decrypted with the password.
    pub(super) sealed: bool,
}

/// One volume of a set that holds several: where its rows lie among the set disk's, and why it
/// may not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SetSpan {
    pub(super) base: u64,
    pub(super) len: u64,
    pub(super) name: String,
    pub(super) read_only: Option<String>,
}

/// What opening a volume of a set again needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SetTarget {
    pub(super) key: SetKey,
    /// The volume's name in the set.
    pub(super) volume: String,
    pub(super) parts: Vec<SetPart>,
}

/// The volume the row starting at `start` of the set lies in, and where in it the row starts.
pub(super) fn target_in(set: &DiskSet, start: u64) -> Option<(SetTarget, u64)> {
    let span = set
        .spans
        .iter()
        .find(|span| start >= span.base && start.saturating_sub(span.base) < span.len)?;
    Some((
        SetTarget {
            key: set.key.clone(),
            volume: span.name.clone(),
            parts: set.parts.clone(),
        },
        start.saturating_sub(span.base),
    ))
}

/// [`target_in`] for writing: why the row may not be written, or where to write it.
pub(super) fn write_in(
    set: &DiskSet,
    start: u64,
    format: Option<&str>,
    encrypted: bool,
) -> Result<(SetTarget, u64), String> {
    if !set.key.kind.is_writable() {
        return Err(match set.key.kind {
            LayerKind::Spaces => "Disk Atlas cannot write to Storage Spaces yet",
            LayerKind::Zfs => "Disk Atlas cannot write to ZFS",
            LayerKind::Btrfs => "Disk Atlas cannot write to Btrfs over several devices yet",
            LayerKind::CoreStorage | LayerKind::ApfsFusion => {
                "Disk Atlas cannot write to a Fusion Drive yet"
            }
            _ => "Disk Atlas cannot write to this kind of set yet",
        }
        .into());
    }
    let group = group_word(set.key.kind);
    // Not checked against an outside tool, so not written.
    if set.key.kind == LayerKind::Ldm && set.parts.iter().any(|part| part.sealed) {
        return Err(format!(
            "Disk Atlas cannot write to a {group} inside LUKS yet"
        ));
    }
    if set.depth > 1 {
        return Err(format!(
            "Disk Atlas cannot write to a {group} that lies on another set yet"
        ));
    }
    if set
        .parts
        .iter()
        .any(|part| part.group != SourceGroup::DiskImages)
    {
        return Err(format!(
            "Writing to a {group} on a physical disk is not supported yet: disk images only"
        ));
    }
    if encrypted {
        return Err(format!(
            "Disk Atlas cannot write to an encrypted volume inside a {group} yet"
        ));
    }
    if let Some(format) = format
        && (format == "APFS" || RebuildFormat::from_name(format).is_some())
    {
        return Err(format!("Disk Atlas cannot write {format} inside a {group}"));
    }
    let (target, offset) =
        target_in(set, start).ok_or_else(|| format!("This volume is not part of the {group}"))?;
    let refusal = set
        .spans
        .iter()
        .find(|span| span.name == target.volume)
        .and_then(|span| span.read_only.as_deref());
    match refusal {
        Some(why) => Err(format!("This volume cannot be written: {why}")),
        None => Ok((target, offset)),
    }
}

/// The disk a writer writes, and for a writer of one volume where that volume starts and whether
/// it is an APFS container.
pub(super) type Writer<'a> = (&'a Disk, Option<(u64, bool)>);

/// Whether writers on `mine` and `theirs` would each open one image for themselves and get in
/// each other's way. Writers of images that allocate (qcow2, sparse) keep their own copy of its
/// tables, so two of them damage it. The volumes of one APFS container go through one writer, so
/// they are not two. Two partitions of a raw image or a fixed VHD share the file's one handle
/// and move nothing under each other.
pub(super) fn opens_an_image_twice((disk, volume): Writer<'_>, theirs: Writer<'_>) -> bool {
    fn images(disk: &Disk) -> Vec<&Path> {
        match &disk.set {
            Some(set) => set.parts.iter().map(|part| part.path.as_path()).collect(),
            None if disk.group == SourceGroup::DiskImages => vec![disk.path.as_path()],
            None => Vec::new(),
        }
    }
    let (other, their_volume) = theirs;
    if disk.id == other.id
        && let (Some((start, apfs)), Some((their_start, their_apfs))) = (volume, their_volume)
    {
        let one_writer = start == their_start && apfs && their_apfs;
        let apart = start != their_start && disk.in_place && disk.set.is_none();
        if one_writer || apart {
            return false;
        }
    }
    let others = images(other);
    images(disk).iter().any(|path| others.contains(path))
}

/// Whether two writers would write one and the same volume, on an image or a physical disk: two
/// ext volumes that name one journal device (a cloned disk) would both write that device. The
/// volumes of one APFS container go through one writer.
pub(super) fn writes_one_place((disk, volume): Writer<'_>, (other, theirs): Writer<'_>) -> bool {
    disk.id == other.id
        && matches!(
            (volume, theirs),
            (Some((start, apfs)), Some((their_start, their_apfs)))
                if start == their_start && !(apfs && their_apfs)
        )
}

/// What the user reads for a set that can be written.
fn group_word(kind: LayerKind) -> &'static str {
    match kind {
        LayerKind::Ldm => "dynamic disk group",
        LayerKind::MdRaid => "RAID set",
        _ => "volume group",
    }
}

/// Each image of `parts` opened once by `open`, and the member of the set `key` on each part.
fn members_again<S: ?Sized + BlockSource + 'static>(
    target: &SetTarget,
    open: impl Fn(&Path) -> EngineResult<Arc<S>>,
    slice: impl Fn(Arc<S>, u64, u64) -> EngineResult<Arc<S>>,
    unseal: impl Fn(Arc<S>) -> EngineResult<Arc<S>>,
) -> EngineResult<Vec<(Member, Arc<S>)>> {
    let mut images: HashMap<&Path, Arc<S>> = HashMap::new();
    let mut found = Vec::new();
    for part in &target.parts {
        if part.group != SourceGroup::DiskImages {
            return Err(Error::unsupported("a set on a physical disk"));
        }
        let whole = match images.get(part.path.as_path()) {
            Some(whole) => Arc::clone(whole),
            None => {
                let whole = open(&part.path)?;
                images.insert(&part.path, Arc::clone(&whole));
                whole
            }
        };
        let mut bytes = slice(whole, part.start, part.len)?;
        if part.sealed {
            bytes = unseal(bytes)?;
        }
        let member = member_on(&bytes)?.ok_or_else(|| {
            Error::unsupported("the disks of the set changed since it was listed")
        })?;
        found.push((member, bytes));
    }
    layer::adopt_orphans(
        &mut found
            .iter_mut()
            .map(|(member, _)| member)
            .collect::<Vec<_>>(),
    );
    if found
        .iter()
        .any(|(member, _)| member.key().as_ref() != Some(&target.key))
    {
        return Err(Error::unsupported(
            "the disks of the set changed since it was listed",
        ));
    }
    Ok(found)
}

fn member_on<S: ?Sized + BlockSource + 'static>(bytes: &Arc<S>) -> EngineResult<Option<Member>> {
    let source: Arc<dyn BlockSource> = Arc::new(AsSource(Arc::clone(bytes)));
    layer::probe(&source)
}

/// A source or a target seen as a source.
struct AsSource<S: ?Sized>(Arc<S>);

impl<S: ?Sized + BlockSource> BlockSource for AsSource<S> {
    fn len(&self) -> u64 {
        self.0.len()
    }

    fn sector_size(&self) -> u32 {
        self.0.sector_size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> EngineResult<()> {
        self.0.read_at(offset, buf)
    }
}

/// What a member inside LUKS says when no password came with the request.
fn sealed_refusal() -> Error {
    Error::ReadOnly {
        reason: "the password of its encrypted disks is needed".into(),
    }
}

impl SetTarget {
    /// A member lies inside LUKS: opening it takes the password.
    pub(super) fn sealed(&self) -> bool {
        self.parts.iter().any(|part| part.sealed)
    }

    /// The volume of `set` this names.
    fn pick(&self, set: layer::Set) -> EngineResult<SetVolume> {
        set.volumes
            .into_iter()
            .find(|volume| volume.name == self.volume)
            .ok_or_else(|| Error::unsupported("the volume is no longer in the set"))
    }

    /// The volume's bytes, read from the images as they are now. Blocking.
    pub(super) fn open_read(&self) -> EngineResult<Arc<dyn BlockSource>> {
        self.open_read_with(None)
    }

    /// [`Self::open_read`] for a set whose members lie inside LUKS. Blocking, and slow by design.
    pub(super) fn open_read_with(
        &self,
        password: Option<&str>,
    ) -> EngineResult<Arc<dyn BlockSource>> {
        let members = members_again::<dyn BlockSource>(
            self,
            |path| Ok(image::open(path)?.source),
            |whole, start, len| Ok(Arc::new(Slice::new(whole, start, len)?)),
            |container| {
                let password = password.ok_or_else(sealed_refusal)?;
                disk_atlas_lib::crypt::luks::open(container)?.unlock_source(password)
            },
        )?;
        let set = layer::assemble(&members)?;
        let source = if self.key.kind == LayerKind::MdRaid {
            set.source
        } else {
            self.pick(set)?.source
        };
        source.ok_or_else(|| Error::unsupported("the volume can no longer be read"))
    }

    /// The volume's bytes for writing. The group is put together again from what the images hold
    /// now, and refused as a whole if it is no longer complete and current. Writes nothing.
    /// Blocking.
    pub(super) fn open_writable(&self) -> EngineResult<Arc<dyn BlockTarget>> {
        self.open_writable_with(None)
    }

    /// [`Self::open_writable`] for a set whose members lie inside LUKS: what is written is
    /// encrypted on its way to the images. Blocking, and slow by design.
    pub(super) fn open_writable_with(
        &self,
        password: Option<&str>,
    ) -> EngineResult<Arc<dyn BlockTarget>> {
        if self.sealed() {
            self.check_images()?;
        }
        let members = members_again::<dyn BlockTarget>(
            self,
            |path| {
                let len = image::open(path)?.source.len();
                open_image_writable(path, 0, len)
            },
            |whole, start, len| Ok(Arc::new(WritableSlice::new(whole, start, len)?)),
            |container| {
                let password = password.ok_or_else(sealed_refusal)?;
                disk_atlas_lib::fs::writable::unlock_luks_writable(container, password)
            },
        )?;
        let set = layer::assemble_writable(&members)?;
        let (target, read_only) = if self.key.kind == LayerKind::MdRaid {
            (set.target, set.read_only)
        } else {
            let volume = self.pick(set)?;
            (volume.target, volume.read_only)
        };
        match (target, read_only) {
            (Some(target), _) => Ok(target),
            (None, why) => Err(Error::ReadOnly {
                reason: why
                    .unwrap_or_else(|| "the volume can no longer be written".into())
                    .into(),
            }),
        }
    }

    /// Why an image of the group cannot be written, or what the question adds about them. Opens
    /// for reading only. Blocking.
    pub(super) fn check_images(&self) -> Result<Option<String>, Error> {
        let mut note = None;
        for part in &self.parts {
            let format = image_write_check(&part.path)?;
            // The view kept from before the writes must go on reading what was written, as it
            // cannot be opened again without the password: only images whose blocks stay put.
            if self.sealed() && format != ImageFormat::Raw {
                return Err(Error::ReadOnly {
                    reason: "a set inside LUKS can be written on raw images only".into(),
                });
            }
            note = note.or_else(|| image_write_note(&part.path));
        }
        Ok(note)
    }
}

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
    /// Members there but behind the others: they missed writes.
    pub stale: u32,
    /// What it was built from; it is built again when this changes.
    pub(super) signature: String,
    /// The disks its members are on.
    pub(super) origins: Vec<DiskId>,
    /// How many layers of sets lie under it, counting itself.
    pub(super) depth: u8,
    /// Where its members lie.
    pub(super) parts: Vec<SetPart>,
    /// Its volumes, when it holds several.
    pub(super) spans: Vec<SetSpan>,
}

/// One set the listed members ask for.
pub(super) struct Wanted {
    pub(super) key: SetKey,
    pub(super) group: SourceGroup,
    pub(super) signature: String,
    pub(super) origins: Vec<DiskId>,
    pub(super) depth: u8,
    pub(super) members: Vec<(Member, Arc<dyn BlockSource>)>,
    pub(super) parts: Vec<SetPart>,
}

/// The sets the members on `disks` ask for, in the order their first member is listed.
pub(super) fn wanted_sets(members: &HashMap<DiskId, Vec<MemberAt>>, disks: &[Disk]) -> Vec<Wanted> {
    let mut wanted: Vec<Wanted> = Vec::new();
    let mut prints: Vec<Vec<String>> = Vec::new();
    // A physical volume with no metadata copy of its own joins the group that lists it.
    let mut members = members.clone();
    layer::adopt_orphans(
        &mut members
            .values_mut()
            .flatten()
            .map(|(member, ..)| member)
            .collect::<Vec<_>>(),
    );
    for disk in disks {
        let depth = disk.set.as_ref().map_or(0, |set| set.depth);
        if depth >= MAX_DEPTH {
            continue;
        }
        for (member, source, start) in members.get(&disk.id).into_iter().flatten() {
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
                        parts: Vec::new(),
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
            set.parts.push(SetPart {
                path: disk.path.clone(),
                group: disk.group,
                start: *start,
                len: source.len(),
                sealed: false,
            });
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
    let short = match state {
        SetState::Degraded => Some("degraded"),
        SetState::Unreadable(_) if level == "ZFS pool" => Some("unavailable"),
        _ => None,
    };
    match (name.is_empty(), short) {
        (false, None) => format!("{name} ({level})"),
        (false, Some(short)) => format!("{name} ({level}, {short})"),
        (true, None) => level.to_owned(),
        (true, Some(short)) => format!("{level} ({short})"),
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
    if let Member::Zfs(_) = member {
        return if member.key().is_some() {
            format!(
                "Part of the ZFS pool \u{201c}{name}\u{201d}. ZFS datasets are not read yet; the pool shows its layout."
            )
        } else {
            "A ZFS spare or cache device. ZFS datasets are not read yet.".to_owned()
        };
    }
    match member {
        Member::Spaces(_) => {
            return "Part of a Storage Spaces pool. Its spaces are under that pool.".to_owned();
        }
        Member::CoreStorage(_) | Member::ApfsFusion(_) => {
            return "One disk of a Fusion Drive. Its files are under the Fusion Drive.".to_owned();
        }
        Member::Ldm(_) => {
            return format!(
                "Part of the dynamic disk group \u{201c}{name}\u{201d}. Its volumes are under that group."
            );
        }
        _ => {}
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
    let missing = set
        .slots
        .saturating_sub(set.present)
        .saturating_sub(set.stale);
    let members = if set.slots == 1 { "member" } else { "members" };
    let mut parts = Vec::new();
    if missing > 0 {
        parts.push(format!("{missing} of {} {members} missing", set.slots));
    }
    if set.stale > 0 {
        parts.push(format!(
            "{} of {} {members} out of date",
            set.stale, set.slots
        ));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The members of a set on disk images, opened again: what was read when they were listed may
/// have been written since. `None` when that is not possible; the listed bytes are then used.
fn fresh_members(
    wanted: &Wanted,
    cache: &Arc<ChunkCache>,
) -> Option<Vec<(Member, Arc<dyn BlockSource>)>> {
    if !wanted.key.kind.is_writable()
        || wanted.depth > 1
        || wanted.parts.iter().any(|part| part.sealed)
    {
        return None;
    }
    let target = SetTarget {
        key: wanted.key.clone(),
        volume: String::new(),
        parts: wanted.parts.clone(),
    };
    members_again::<dyn BlockSource>(
        &target,
        |path| {
            cached(image::open(path)?.source, cache, "image")
                .map_err(|_| Error::unsupported("an image that cannot be read"))
        },
        |whole, start, len| Ok(Arc::new(Slice::new(whole, start, len)?)),
        |_| Err(sealed_refusal()),
    )
    .ok()
}

/// Puts a set together and works out what it holds. Blocking.
pub(super) fn scan_set(wanted: &Wanted, cache: &Arc<ChunkCache>) -> (PreparedDisk, DiskSet) {
    let path = PathBuf::from(format!(
        "layer://{}/{}",
        wanted.key.kind.slug(),
        wanted.key.id
    ));
    let fresh = fresh_members(wanted, cache);
    let mut stale = 0;
    let (name, level, state, present, slots, source, volumes, containers, read_only, about) =
        match layer::assemble(fresh.as_deref().unwrap_or(&wanted.members))
            .inspect(|set| stale = set.stale)
        {
            Ok(set) => (
                set.name,
                set.level,
                set.state,
                set.present,
                set.slots,
                set.source,
                set.volumes,
                set.containers,
                set.read_only,
                set.about,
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
                    Vec::new(),
                    None,
                    None,
                )
            }
        };
    let label = set_label(&name, level, &state);
    let size = match &source {
        Some(source) => source.len(),
        None if let Some(about) = &about => about.size,
        // A container spans its members.
        None => wanted
            .members
            .iter()
            .fold(0, |sum: u64, (_, bytes)| sum.saturating_add(bytes.len())),
    };
    let found = Found::plain(wanted.group, label, path, size);
    let mut spans = Vec::new();
    // An MD array is one volume of its own: what may not be written of it is said once.
    if wanted.key.kind == LayerKind::MdRaid && source.is_some() {
        spans.push(SetSpan {
            base: 0,
            len: size,
            name: String::new(),
            read_only,
        });
    }
    let prepared = match (source, &state) {
        (Some(source), _) => prepare(found, Ok(source)),
        // Described and not read, whether or not it could be imported.
        (None, _) if let Some(about) = about => {
            prepare(found, Err(Availability::Failed(about.text.into())))
        }
        (None, SetState::Unreadable(why)) => prepare(
            found,
            Err(Availability::Failed(
                format!("This set cannot be read: {why}.").into(),
            )),
        ),
        (None, _) if wanted.key.kind.has_volumes() => {
            prepare_volumes(found, wanted.key.kind, volumes, &mut spans)
        }
        (None, _) if !containers.is_empty() => {
            prepare_container(found, wanted.key.kind, containers)
        }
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
        stale,
        signature: wanted.signature.clone(),
        origins: wanted.origins.clone(),
        depth: wanted.depth,
        parts: wanted.parts.clone(),
        spans,
    };
    (prepared, set)
}

/// Lists the volumes of a container that spans a set's members (Fusion Drive).
fn prepare_container(
    found: Found,
    kind: LayerKind,
    containers: Vec<ContainerVolume>,
) -> PreparedDisk {
    let (format, content) = match kind {
        LayerKind::CoreStorage => ("Core Storage", Content::CoreStorage),
        LayerKind::Btrfs => ("Btrfs", Content::Btrfs),
        _ => ("APFS", Content::Apfs),
    };
    let plan = VolumePlan {
        label: found.label.clone(),
        start: 0,
        len: found.size,
        format,
        content,
        system: None,
        member: None,
    };
    PreparedDisk {
        volumes: container_volumes(&plan, containers),
        found,
        scheme: None,
        whole: None,
        members: Vec::new(),
    }
}

/// Lists the named volumes of a set (LVM, Dynamic Disks, a pool's spaces) as the volumes of its disk. Each is laid out and
/// mounted on its own bytes, then placed after the one before it: two volumes of a disk must not
/// share a place, or they would be taken for one partition. Blocking.
fn prepare_volumes(
    mut found: Found,
    kind: LayerKind,
    volumes: Vec<SetVolume>,
    spans: &mut Vec<SetSpan>,
) -> PreparedDisk {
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
                    Some(failure) => vec![unmounted(kind, &volume, failure)],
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
                    kind,
                    &volume,
                    Availability::Failed(format!("This volume cannot be read: {why}.").into()),
                )]
            }
        };
        for row in &mut own {
            row.plan.start = row.plan.start.saturating_add(base);
        }
        spans.push(SetSpan {
            base,
            len: volume.len,
            name: volume.name.clone(),
            read_only: volume.read_only.clone(),
        });
        rows.append(&mut own);
        base = base.saturating_add(volume.len);
    }
    found.size = base;
    let whole = rows.is_empty().then(|| {
        Availability::Failed(match kind {
            LayerKind::Spaces => "This pool holds no spaces.".into(),
            _ => format!("This {} holds no volumes.", group_word(kind)).into(),
        })
    });
    PreparedDisk {
        found,
        scheme: None,
        volumes: rows,
        whole,
        members,
    }
}

/// The row of a volume that has nothing to mount.
fn unmounted(kind: LayerKind, volume: &SetVolume, availability: Availability) -> PreparedVolume {
    PreparedVolume {
        plan: VolumePlan {
            label: volume.name.clone(),
            start: 0,
            len: volume.len,
            format: kind.member_format(),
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
        need: None,
        journal_of: None,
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
            let mut wanted = wanted_sets(&self.members, &self.disks);
            for set in &mut wanted {
                for part in &mut set.parts {
                    // The member was listed from the decrypted bytes, which are shorter
                    // than the container they are opened from.
                    if let Some(len) = self.sealed.get(&(part.path.clone(), part.start)) {
                        part.sealed = true;
                        part.len = *len;
                    }
                }
            }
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
            self.close_writers_at(at, cx);
            removed.extend(self.remove_disk_at(at, cx));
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
            let cache = Arc::clone(&self.cache);
            cx.spawn(async move |this, cx| {
                let key = wanted.key.clone();
                let signature = wanted.signature.clone();
                let Some(prepared) = cx
                    .background_executor()
                    .spawn_caught("set assembly", async move { scan_set(&wanted, &cache) })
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

    /// Closes what is being written on the disk at `at` before that disk goes: a set that is put
    /// together again must not go on being written through the old one.
    fn close_writers_at(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(volumes) = self.disks.get(at).map(|disk| disk.volumes.clone()) else {
            return;
        };
        let writers = self.take_writers_of(&volumes);
        if writers.is_empty() {
            return;
        }
        cx.background_executor()
            .spawn(async move {
                for writer in writers {
                    if let Err(error) = writer.close() {
                        tracing::warn!(%error, "closing a volume of a set that changed failed");
                    }
                }
            })
            .detach();
        cx.emit(SourcesEvent::WritingChanged);
    }

    /// Lists a newly built set, in place of the one it replaces.
    fn show_set(&mut self, (prepared, set): (PreparedDisk, DiskSet), cx: &mut Context<Self>) {
        let at = self
            .disks
            .iter()
            .position(|disk| disk.set.as_ref().is_some_and(|have| have.key == set.key));
        let old = at.map(|at| {
            self.close_writers_at(at, cx);
            self.remove_disk_at(at, cx)
        });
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
