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

//! The release bar's test kit (`atlas_fs_core::testkit`, `y4-writers.md` section 2.4) driven
//! end to end by a finished writer: the standard operations on a journaled HFS+ volume, each cut
//! at every point and in every way. Every writer of Y4 proves itself the same way.

use std::sync::Arc;

use atlas_fs_core::testkit::{CutMode, ops, run_crash_cuts};

use crate::fs::FileSystem;
use crate::fs::hfsplus::check::check;
use crate::fs::hfsplus::journal;
use crate::fs::hfsplus::test_blank::{Blank, BlankJournal, blank};
use crate::fs::hfsplus::volume_header::read_header;
use crate::fs::probe::Content;
use crate::fs::writable::mount_writable;
use crate::io::block::{BlockSource, BlockTarget, MemSource, MemTarget};

fn writable(target: Arc<dyn BlockTarget>) -> crate::error::Result<Arc<dyn FileSystem>> {
    mount_writable(target, Content::HfsPlus, 0)
}

/// The image of a volume holding what `op` sets up.
fn prepared(op: &ops::Op) -> Vec<u8> {
    let empty = blank(&Blank {
        total_blocks: 1024,
        journal: Some(BlankJournal::default()),
        ..Blank::default()
    });
    let target = Arc::new(MemTarget::new(empty));
    let fs = writable(target.clone()).unwrap();
    op.prepare(fs.as_ref()).unwrap();
    fs.writer().unwrap().close().unwrap();
    drop(fs);
    target.snapshot()
}

/// What an image left by a cut must be, as macOS would see it (the journal replayed): sound,
/// and holding the files from before the operation or from after it.
fn judge(op: &ops::Op, own: &[String], image: &[u8]) -> Result<(), String> {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image.to_vec()));
    let header = read_header(&*source).map_err(|e| format!("header: {e}"))?;
    let opened = journal::open(Arc::clone(&source), 0, &header).map_err(|e| format!("{e}"))?;
    let report = check(opened.device);
    // A cut volume is still marked mounted, which the checker says.
    if let Some(problem) = report
        .problems
        .iter()
        .find(|problem| !problem.contains("not cleanly unmounted"))
    {
        return Err(format!("check: {problem}"));
    }
    let fs = crate::fs::hfsplus::mount(source).map_err(|e| format!("mount: {e}"))?;
    let before = ops::verify(&fs, &op.before(), true, own);
    let after = ops::verify(&fs, &op.after(), true, own);
    if before.is_empty() || after.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "neither the files before ({before:?}) nor after ({after:?})"
        ))
    }
}

#[test]
fn the_standard_operations_on_hfs_plus_survive_a_cut_anywhere() {
    let mut cut = 0;
    for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
        let image = prepared(&op);
        // The names the volume has of its own.
        let own = {
            let fs = writable(Arc::new(MemTarget::new(prepared(&ops::Op {
                name: "nothing",
                setup: Vec::new(),
                steps: Vec::new(),
                heavy: false,
            }))))
            .unwrap();
            ops::top_names(fs.as_ref()).unwrap()
        };
        for mode in [CutMode::Fail, CutMode::DropSilently, CutMode::TearSector] {
            let report = run_crash_cuts(
                mode,
                &mut || image.clone(),
                &mut |target| {
                    let fs = writable(target)?;
                    op.run(fs.as_ref())?;
                    fs.writer().expect("writable").close()
                },
                &mut |_, left| judge(&op, &own, left),
            )
            .unwrap_or_else(|e| panic!("{}: {e}", op.name));
            assert!(report.writes > 0, "{}", op.name);
            assert!(report.is_clean(), "{} ({mode:?}): {report}", op.name);
            cut += report.points.len();
        }
    }
    assert!(cut > 100, "{cut}");
}

/// The large file and the large folder: whole runs, read back and checked.
#[test]
fn the_heavy_standard_operations_read_back_as_written() {
    for op in ops::standard(4096)
        .into_iter()
        .filter(|op| op.name == "create-large")
    {
        let empty = blank(&Blank {
            total_blocks: 20_000,
            journal: Some(BlankJournal::default()),
            ..Blank::default()
        });
        let target = Arc::new(MemTarget::new(empty));
        let fs = writable(target.clone()).unwrap();
        let own = ops::top_names(fs.as_ref()).unwrap();
        op.prepare(fs.as_ref()).unwrap();
        op.run(fs.as_ref()).unwrap();
        fs.writer().unwrap().close().unwrap();
        drop(fs);
        let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(target.snapshot()));
        let report = check(Arc::clone(&source));
        assert!(report.is_clean(), "{}: {report}", op.name);
        let fs = crate::fs::hfsplus::mount(source).unwrap();
        let wrong = ops::verify(&fs, &op.after(), true, &own);
        assert!(wrong.is_empty(), "{}: {wrong:?}", op.name);
    }
}
