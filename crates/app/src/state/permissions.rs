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

//! The Permissions section for a volume that keeps Windows security descriptors (NTFS), read-only
//! (`y3-ntfs-write.md` 7.4): the owner and group, whether the item takes permissions from its
//! parent, one row per access control entry as the Security tab words them, and an Advanced group
//! with every entry raw (type, trustee, mask in hex, applies to).

use std::sync::Arc;

use disk_atlas_lib::fs::Metadata;
use disk_atlas_lib::fs::ntfs::security::{
    Ace, AceKind, AclSlot, Descriptor, Sid, ace_flags, control, rights,
};
use gpui::SharedString;

use crate::state::facts::{Fact, SectionState, permissions_item};

/// The section when the volume can hand out a descriptor: the rows `permissions_item` makes, then
/// the security rows. A volume with no descriptor for the item (`Ok(None)`) keeps the first alone.
pub fn permissions_with_security(
    md: &Metadata,
    security: &Result<Option<Arc<[u8]>>, SharedString>,
    folder: bool,
) -> SectionState {
    let mut rows = match permissions_item(md, None) {
        SectionState::Ready(rows) => rows,
        _ => Vec::new(),
    };
    match security {
        Err(text) => return SectionState::Failed(text.clone()),
        Ok(None) => {}
        Ok(Some(raw)) => match Descriptor::parse(raw) {
            Ok(descriptor) => rows.extend(security_facts(&descriptor, folder)),
            Err(_) => rows.push(Fact::new(
                "Access list",
                "The security descriptor on the disk is damaged.",
            )),
        },
    }
    if rows.is_empty() {
        SectionState::Absent
    } else {
        SectionState::Ready(rows)
    }
}

/// The name Windows shows for `sid`: well-known ones by name, the rest as `S-1-5-21-...`.
fn principal(sid: &Sid) -> String {
    sid.well_known_name()
        .map_or_else(|| sid.to_string(), str::to_owned)
}

fn principal_of(sid: Option<&Sid>) -> String {
    sid.map_or_else(|| "(none)".to_owned(), principal)
}

/// The rights of a mask in the Security tab's words.
fn rights_text(mask: u32) -> String {
    let simple = rights::Simple::of(mask);
    match (simple.label(), simple.special) {
        (Some(label), false) => label.to_owned(),
        (Some(label), true) => format!("{label} and more"),
        (None, _) => "Special".to_owned(),
    }
}

/// Where an entry applies, as the Advanced view's "Applies to" column says it.
fn applies_to(ace: &Ace, folder: bool) -> String {
    let objects = ace.flags & ace_flags::OBJECT_INHERIT != 0;
    let containers = ace.flags & ace_flags::CONTAINER_INHERIT != 0;
    let only = ace.flags & ace_flags::INHERIT_ONLY != 0;
    if !folder {
        return "This file".to_owned();
    }
    let mut text = match (objects, containers, only) {
        (false, false, _) => "This folder only",
        (true, true, false) => "This folder, subfolders and files",
        (true, true, true) => "Subfolders and files only",
        (false, true, false) => "This folder and subfolders",
        (false, true, true) => "Subfolders only",
        (true, false, false) => "This folder and files",
        (true, false, true) => "Files only",
    }
    .to_owned();
    if ace.flags & ace_flags::NO_PROPAGATE_INHERIT != 0 && (objects || containers) {
        text.push_str(" (one level)");
    }
    text
}

fn kind_word(ace: &Ace) -> &'static str {
    match ace.kind() {
        AceKind::Allow => "Allow",
        AceKind::Deny => "Deny",
        AceKind::Audit => "Audit",
        AceKind::Alarm => "Alarm",
        AceKind::Special => "Special entry",
    }
}

/// The rows for a descriptor: owner, group, inheritance, the entries, then the Advanced group.
pub fn security_facts(descriptor: &Descriptor, folder: bool) -> Vec<Fact> {
    let mut rows = vec![
        Fact::new("Owner", principal_of(descriptor.owner.as_ref())).copying(
            descriptor
                .owner
                .as_ref()
                .map_or_else(String::new, ToString::to_string),
        ),
        Fact::new("Group", principal_of(descriptor.group.as_ref())).copying(
            descriptor
                .group
                .as_ref()
                .map_or_else(String::new, ToString::to_string),
        ),
    ];
    let protected = descriptor.control & control::DACL_PROTECTED != 0;
    rows.push(Fact::new(
        "Inheritance",
        if protected {
            "Off: this item does not take permissions from its parent folder"
        } else {
            "On: permissions can come from the parent folder"
        },
    ));
    match &descriptor.dacl {
        AclSlot::Absent => rows.push(Fact::new("Access list", "None recorded")),
        AclSlot::Null => rows.push(Fact::new(
            "Access list",
            "Everyone has full control (the list is empty by design)",
        )),
        AclSlot::Acl(acl) => {
            if acl.aces.is_empty() {
                rows.push(Fact::new("Access list", "Empty: nobody has access"));
            }
            // An entry of a special kind, or one that only passes on to the items inside the
            // folder (CREATOR OWNER on most folders), is not a permission of this item: the basic
            // view leaves it to Advanced, as Windows does.
            let mut elsewhere = 0usize;
            for ace in &acl.aces {
                if ace.kind() == AceKind::Special || ace.flags & ace_flags::INHERIT_ONLY != 0 {
                    elsewhere = elsewhere.saturating_add(1);
                    continue;
                }
                let mut value = format!("{}: {}", kind_word(ace), rights_text(ace.mask));
                if ace.inherited() {
                    value.push_str(" (inherited)");
                }
                rows.push(
                    Fact::new(principal_of(ace.sid.as_ref()), value).copying(
                        ace.sid
                            .as_ref()
                            .map_or_else(String::new, ToString::to_string),
                    ),
                );
            }
            if elsewhere > 0 {
                rows.push(Fact::new(
                    "Other entries",
                    format!("{elsewhere} for items inside this folder or of a special kind (see Advanced)"),
                ));
            }
        }
    }
    rows.push(Fact::head("Advanced"));
    if let Some(acl) = descriptor.dacl.acl() {
        for (index, ace) in acl.aces.iter().enumerate() {
            let who = principal_of(ace.sid.as_ref());
            let mut value = if ace.kind() == AceKind::Special {
                format!("type 0x{:02X}, mask 0x{:08X}", ace.ty, ace.mask)
            } else {
                format!("{} {who}, mask 0x{:08X}", kind_word(ace), ace.mask)
            };
            value.push_str(", ");
            value.push_str(&applies_to(ace, folder));
            if ace.inherited() {
                value.push_str(", inherited");
            }
            rows.push(Fact::new(
                format!("Entry {}", index.saturating_add(1)),
                value,
            ));
        }
    }
    if let AclSlot::Acl(acl) = &descriptor.sacl {
        rows.push(Fact::new("Audit entries", format!("{}", acl.aces.len())));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use disk_atlas_lib::fs::ntfs::security::ace_type;

    fn sid(text: &str) -> Sid {
        Sid::parse_str(text).unwrap()
    }

    fn ace_bytes(ty: u8, flags: u8, mask: u32, who: &Sid) -> Vec<u8> {
        let s = who.to_bytes();
        let mut v = vec![ty, flags];
        v.extend_from_slice(&u16::try_from(8 + s.len()).unwrap().to_le_bytes());
        v.extend_from_slice(&mask.to_le_bytes());
        v.extend_from_slice(&s);
        v
    }

    /// A descriptor owned by Administrators with the given ACEs and control bits.
    fn descriptor(aces: &[Vec<u8>], extra: u16) -> Descriptor {
        let owner = sid("S-1-5-32-544").to_bytes();
        let body: Vec<u8> = aces.concat();
        let mut acl = vec![2, 0];
        acl.extend_from_slice(&u16::try_from(8 + body.len()).unwrap().to_le_bytes());
        acl.extend_from_slice(&u16::try_from(aces.len()).unwrap().to_le_bytes());
        acl.extend_from_slice(&[0, 0]);
        acl.extend_from_slice(&body);
        let mut v = vec![1, 0];
        let ctl = control::SELF_RELATIVE | control::DACL_PRESENT | extra;
        v.extend_from_slice(&ctl.to_le_bytes());
        for off in [20u32, 0, 0, u32::try_from(20 + owner.len()).unwrap()] {
            v.extend_from_slice(&off.to_le_bytes());
        }
        v.extend_from_slice(&owner);
        v.extend_from_slice(&acl);
        Descriptor::parse(&v).unwrap()
    }

    fn value<'a>(rows: &'a [Fact], label: &str) -> Option<&'a str> {
        rows.iter()
            .find(|f| f.label.as_ref() == label)
            .map(|f| f.value.as_ref())
    }

    #[test]
    fn a_folder_descriptor_reads_like_the_security_tab() {
        let oi_ci = ace_flags::OBJECT_INHERIT | ace_flags::CONTAINER_INHERIT;
        let d = descriptor(
            &[
                ace_bytes(
                    ace_type::ALLOWED,
                    oi_ci,
                    rights::FULL_CONTROL,
                    &sid("S-1-5-18"),
                ),
                ace_bytes(
                    ace_type::ALLOWED,
                    oi_ci | ace_flags::INHERITED,
                    rights::READ_EXECUTE,
                    &sid("S-1-5-32-545"),
                ),
                ace_bytes(ace_type::DENIED, 0, 0x2, &sid("S-1-1-0")),
            ],
            control::DACL_PROTECTED,
        );
        let rows = security_facts(&d, true);
        assert_eq!(value(&rows, "Owner"), Some("Administrators"));
        assert_eq!(value(&rows, "SYSTEM"), Some("Allow: Full control"));
        assert_eq!(
            value(&rows, "Users"),
            Some("Allow: Read & execute (inherited)")
        );
        assert_eq!(value(&rows, "Everyone"), Some("Deny: Special"));
        assert!(value(&rows, "Inheritance").unwrap().starts_with("Off"));
        let advanced = value(&rows, "Entry 2").unwrap();
        assert!(advanced.contains("mask 0x001200A9"), "{advanced}");
        assert!(advanced.contains("This folder, subfolders and files"));
        assert!(advanced.ends_with("inherited"));
        assert!(
            rows.iter()
                .any(|f| f.heading && f.label.as_ref() == "Advanced")
        );
    }

    #[test]
    fn a_file_has_no_applies_to_scope_and_unknown_sids_show_as_text() {
        let who = sid("S-1-5-21-1004336348-1177238915-682003330-1001");
        let d = descriptor(&[ace_bytes(ace_type::ALLOWED, 0, rights::MODIFY, &who)], 0);
        let rows = security_facts(&d, false);
        assert_eq!(value(&rows, &who.to_string()), Some("Allow: Modify"));
        assert!(value(&rows, "Entry 1").unwrap().ends_with("This file"));
        assert!(value(&rows, "Inheritance").unwrap().starts_with("On"));
    }

    #[test]
    fn an_entry_that_only_passes_down_is_not_a_permission_of_the_folder_itself() {
        let d = descriptor(
            &[
                ace_bytes(
                    ace_type::ALLOWED,
                    ace_flags::OBJECT_INHERIT
                        | ace_flags::CONTAINER_INHERIT
                        | ace_flags::INHERIT_ONLY,
                    rights::FULL_CONTROL,
                    &sid("S-1-3-0"),
                ),
                ace_bytes(ace_type::ALLOWED, 0, rights::READ, &sid("S-1-1-0")),
            ],
            0,
        );
        let rows = security_facts(&d, true);
        assert!(value(&rows, "CREATOR OWNER").is_none_or(|v| !v.starts_with("Allow")));
        assert_eq!(value(&rows, "Everyone"), Some("Allow: Read"));
        assert!(value(&rows, "Other entries").unwrap().starts_with('1'));
        assert!(
            value(&rows, "Entry 1")
                .unwrap()
                .contains("Subfolders and files only")
        );
    }

    #[test]
    fn an_object_ace_is_listed_as_special_in_advanced_only() {
        let mut ace = vec![0x05u8, 0];
        let s = sid("S-1-1-0").to_bytes();
        ace.extend_from_slice(&u16::try_from(12 + s.len()).unwrap().to_le_bytes());
        ace.extend_from_slice(&0x20u32.to_le_bytes());
        ace.extend_from_slice(&0u32.to_le_bytes());
        ace.extend_from_slice(&s);
        let rows = security_facts(&descriptor(&[ace], 0), true);
        assert!(value(&rows, "Everyone").is_none());
        assert!(value(&rows, "Entry 1").unwrap().starts_with("type 0x05"));
    }

    /// A `Metadata` to pass along: the type is `non_exhaustive`, so the host's answer is the way
    /// to get one.
    fn metadata() -> Metadata {
        use disk_atlas_lib::fs::FileSystem;
        use disk_atlas_lib::fs::native::NativeFs;
        let fs = NativeFs::new(std::env::temp_dir(), "Volume").expect("folder opens");
        let mut metadata = fs.metadata(fs.root()).expect("root has metadata");
        metadata.owner = None;
        metadata
    }

    #[test]
    fn the_section_has_rows_when_a_descriptor_comes_and_none_when_it_does_not() {
        let md = metadata();
        let d = descriptor(
            &[ace_bytes(
                ace_type::ALLOWED,
                0,
                rights::READ,
                &sid("S-1-1-0"),
            )],
            0,
        );
        let mut raw = Vec::new();
        // Re-encode through the parse of a byte-exact copy: build it again.
        let owner = sid("S-1-5-32-544").to_bytes();
        let aces = ace_bytes(ace_type::ALLOWED, 0, rights::READ, &sid("S-1-1-0"));
        let mut acl = vec![2, 0];
        acl.extend_from_slice(&u16::try_from(8 + aces.len()).unwrap().to_le_bytes());
        acl.extend_from_slice(&1u16.to_le_bytes());
        acl.extend_from_slice(&[0, 0]);
        acl.extend_from_slice(&aces);
        raw.extend_from_slice(&[1, 0]);
        raw.extend_from_slice(&(control::SELF_RELATIVE | control::DACL_PRESENT).to_le_bytes());
        for off in [20u32, 0, 0, u32::try_from(20 + owner.len()).unwrap()] {
            raw.extend_from_slice(&off.to_le_bytes());
        }
        raw.extend_from_slice(&owner);
        raw.extend_from_slice(&acl);
        assert_eq!(Descriptor::parse(&raw).unwrap(), d);
        let shared: Arc<[u8]> = Arc::from(raw);

        let SectionState::Ready(rows) = permissions_with_security(&md, &Ok(Some(shared)), false)
        else {
            panic!("a descriptor gives rows");
        };
        assert_eq!(value(&rows, "Everyone"), Some("Allow: Read"));
        // No descriptor, no rows from this volume: the section stays out of the window.
        assert!(matches!(
            permissions_with_security(&md, &Ok(None), false),
            SectionState::Absent
        ));
        // A damaged one is said, not hidden; a failed read is a failed section.
        let bad: Arc<[u8]> = Arc::from(vec![9u8; 40]);
        let SectionState::Ready(rows) = permissions_with_security(&md, &Ok(Some(bad)), false)
        else {
            panic!("a damaged descriptor still says so");
        };
        assert!(value(&rows, "Access list").unwrap().contains("damaged"));
        assert!(matches!(
            permissions_with_security(&md, &Err("no".into()), false),
            SectionState::Failed(_)
        ));
    }
}
