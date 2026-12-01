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

use disk_atlas_lib::fs::ntfs::security::{Ace, Acl};

use super::*;

fn sid(text: &str) -> Sid {
    Sid::parse_str(text).unwrap()
}

fn everyone() -> Sid {
    sid("S-1-1-0")
}

fn users() -> Sid {
    sid("S-1-5-32-545")
}

/// A descriptor owned by Administrators with `aces`.
fn descriptor(aces: Vec<Ace>) -> Descriptor {
    Descriptor {
        control: control::DACL_PRESENT | 0x8000,
        owner: Some(sid("S-1-5-32-544")),
        group: Some(sid("S-1-5-18")),
        dacl: AclSlot::Acl(Acl::new(aces)),
        sacl: AclSlot::Absent,
    }
}

fn allow(flags: u8, mask: u32, who: Sid) -> Ace {
    Ace::new(ace_type::ALLOWED, flags, mask, who)
}

fn one(mask: u32, folder: bool) -> Draft {
    Draft::new(descriptor(vec![allow(0, mask, users())]), folder, None)
}

#[test]
fn ticking_adds_a_box_and_unticking_keeps_the_ones_that_do_not_contain_it() {
    use Right::*;
    let mut draft = one(rights::FULL_CONTROL, false);
    draft.click(0, true, FullControl);
    assert_eq!(draft.entries()[0].allow, rights::MODIFY);
    draft.click(0, true, Modify);
    assert_eq!(
        draft.entries()[0].allow,
        rights::READ_EXECUTE | rights::WRITE
    );
    draft.click(0, true, ReadExecute);
    assert_eq!(draft.entries()[0].allow, rights::READ | rights::WRITE);
    draft.click(0, true, Read);
    assert_eq!(draft.entries()[0].allow, rights::WRITE);
    draft.click(0, true, Write);
    // Every box off: the row stays so it can be ticked again.
    assert_eq!(draft.entries()[0].allow, 0);
    draft.click(0, true, Modify);
    assert_eq!(draft.entries()[0].allow, rights::MODIFY);
}

#[test]
fn a_deny_is_written_without_synchronize_and_takes_the_allow_away() {
    let mut draft = one(rights::MODIFY, false);
    draft.click(0, false, Right::Write);
    let entry = &draft.entries()[0];
    assert!(Right::Write.ticked(entry.deny) && entry.editable());
    assert!(!Right::Write.ticked(entry.allow) && !Right::Modify.ticked(entry.allow));
    let written = Descriptor::parse(&draft.bytes().unwrap()).unwrap();
    let aces = &written.dacl.acl().unwrap().aces;
    assert_eq!(aces[0].ty, ace_type::DENIED, "denies come first");
    assert_eq!(aces[0].mask, rights::WRITE & !SYNCHRONIZE);

    // A deny of full control keeps it, as Windows writes it.
    let mut draft = one(rights::READ, false);
    draft.click(0, false, Right::FullControl);
    let written = Descriptor::parse(&draft.bytes().unwrap()).unwrap();
    assert_eq!(
        written.dacl.acl().unwrap().aces[0].mask,
        rights::FULL_CONTROL
    );
    assert!(draft.problem().is_some(), "nobody could open it");
}

#[test]
fn rights_the_boxes_cannot_express_are_only_removed() {
    // Delete alone is no box.
    let mut draft = one(rights::READ | 0x0001_0000, false);
    assert!(!draft.entries()[0].editable());
    draft.click(0, true, Right::Write);
    assert!(!draft.changed());
    draft.remove(0);
    assert!(draft.entries().is_empty() && draft.changed());

    // Nor is a scope the tab has no name for.
    let flags = ace_flags::OBJECT_INHERIT | ace_flags::NO_PROPAGATE_INHERIT;
    let draft = Draft::new(
        descriptor(vec![allow(flags, rights::READ, users())]),
        true,
        None,
    );
    assert!(!draft.entries()[0].editable());
}

#[test]
fn an_added_account_reaches_below_a_folder_and_not_a_file() {
    let start = descriptor(vec![allow(0, rights::FULL_CONTROL, users())]);
    let mut folder = Draft::new(start.clone(), true, None);
    assert!(!folder.reaches_below() && !folder.changed());
    let at = folder.add(&everyone());
    assert_eq!(
        folder.entries()[at].applies_to(),
        "This folder, subfolders and files"
    );
    assert!(folder.reaches_below());
    assert_eq!(folder.add(&everyone()), at, "no second row");
    folder.remove(at);
    assert!(!folder.reaches_below());

    let mut file = Draft::new(start.clone(), false, None);
    file.add(&everyone());
    file.set_replace(true);
    assert!(file.changed() && !file.replace() && !file.reaches_below());

    // The owner alone changes nothing inside.
    let mut folder = Draft::new(start, true, None);
    folder.set_owner(everyone());
    assert!(folder.changed() && !folder.reaches_below());
    assert_eq!(folder.owner(), Some(&everyone()));
}

#[test]
fn replace_needs_something_to_pass_on() {
    let mut draft = Draft::new(
        descriptor(vec![allow(0, rights::FULL_CONTROL, users())]),
        true,
        None,
    );
    draft.set_replace(true);
    assert!(draft.reaches_below() && draft.problem().is_some());
    draft.add(&everyone());
    assert_eq!(draft.problem(), None);
}

#[test]
fn inheritance_goes_off_keeping_or_dropping_and_comes_back_with_a_parent() {
    let inherited = allow(ace_flags::INHERITED, rights::READ, everyone());
    let start = descriptor(vec![allow(0, rights::MODIFY, users()), inherited]);
    let parent = descriptor(vec![allow(
        ace_flags::OBJECT_INHERIT | ace_flags::CONTAINER_INHERIT,
        rights::READ,
        everyone(),
    )]);

    let mut draft = Draft::new(start.clone(), false, Some(parent));
    assert!(draft.inherits() && draft.entries()[1].inherited);
    assert!(!draft.entries()[1].editable());
    draft.set_inheritance(Inheritance::KeepAsOwn);
    assert!(!draft.inherits());
    assert!(draft.entries().iter().all(|e| !e.inherited));
    assert_eq!(draft.entries().len(), 2);
    draft.set_inheritance(Inheritance::Enable);
    assert!(draft.inherits() && draft.entries().iter().any(|e| e.inherited));

    let mut draft = Draft::new(start, false, None);
    draft.set_inheritance(Inheritance::Remove);
    assert_eq!(draft.entries().len(), 1);
    assert!(!draft.can_enable());
    draft.set_inheritance(Inheritance::Enable);
    assert!(!draft.inherits(), "no parent to take from");
}

#[test]
fn a_list_nobody_edited_keeps_its_order() {
    // An allow before a deny: Windows calls it incorrectly ordered, and reordering it would
    // change who gets in.
    let aces = vec![
        allow(0, rights::READ, users()),
        Ace::new(ace_type::DENIED, 0, 0x2, everyone()),
    ];
    let mut draft = Draft::new(descriptor(aces), false, None);
    assert!(draft.unordered() && !one(rights::READ, false).unordered());
    draft.set_owner(everyone());
    let written = Descriptor::parse(&draft.bytes().unwrap()).unwrap();
    let types: Vec<u8> = written
        .dacl
        .acl()
        .unwrap()
        .aces
        .iter()
        .map(|a| a.ty)
        .collect();
    assert_eq!(types, [ace_type::ALLOWED, ace_type::DENIED]);
}

#[test]
fn no_list_at_all_is_said_and_adding_an_account_makes_one() {
    let mut start = descriptor(Vec::new());
    start.dacl = AclSlot::Null;
    let mut draft = Draft::new(start, false, None);
    assert!(draft.open_to_everyone() && draft.entries().is_empty() && !draft.changed());
    draft.add(&users());
    assert!(!draft.open_to_everyone() && draft.changed());
    assert_eq!(draft.problem(), None);
}

#[test]
fn a_principal_is_a_sid_a_common_name_or_what_the_computer_finds() {
    let none = |_: &str| None;
    assert_eq!(principal_from(" everyone ", none), Some(everyone()));
    assert_eq!(principal_from("S-1-5-32-545", none), Some(users()));
    assert_eq!(principal_from("users", none), Some(users()));
    assert_eq!(principal_from("", none), None);
    assert_eq!(principal_from("S-1-", none), None);
    assert_eq!(principal_from("nobody here", none), None);
    assert_eq!(
        principal_from("PC\\julie", |_| Some(users())),
        Some(users())
    );
}
