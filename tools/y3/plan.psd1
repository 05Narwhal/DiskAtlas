# Y3 plan for the lane tooling in tools/lanes (see tools/lanes/README.md). Everything Y3-specific lives here.
# A later plan copies this file, changes the names, lanes, units, efforts and prompts, and nothing else.
@{
    Name      = 'y3'                       # pane prefix (y3-f, y3-manager, y3-super), worktrees .worktrees/y3-<lane>
    Title     = 'Y3'
    Repo      = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
    Data      = 'X:\disk-atlas-testing\y3-run'   # supervisor log, events, answers, state, heartbeat
    PlanDoc   = '.claude/docs/y3-lanes.md'
    Progress  = '.claude/docs/y3-progress'
    Model     = 'sonnet'
    Manager   = @{ Model = 'haiku'; Effort = 'low' }
    Env       = @{ CARGO_BUILD_JOBS = '4' }
    MinFreeGB = 6                          # no unit is (re)launched while less RAM than this is free
    DevBranch = 'dev'                      # lane branches must be on it before a hand-off (the supervisor's check)
    GateOwners = @('hand-check', 'chkdsk')  # owners besides units that an 'unverified' Open item may have

    # The admin lane (tools/lanes/admin.ps1): an elevated runner outside ordo that runs jobs the manager queues.
    # Allow: scripts it runs without asking (repo-relative). Anything else runs only after Julian answers "Run".
    Admin     = @{ Allow = @('tools/y3/check-ntfs.ps1', 'tools/make-bitlocker-test-vhd.ps1'); TimeoutMin = 90 }

    # The ordo main window, set by start-all.ps1 (visible size in px, centered), whatever ordo restored or read.
    Ordo      = @{ CenterW = 660; CenterH = 300 }

    LaneOrder = @('F', 'N', 'S', 'A')
    Lanes     = @{
        F = @{ Branch = 'y3-f-found';  Units = @('F0', 'F1', 'F2', 'F3', 'F4') }
        N = @{ Branch = 'y3-n-ntfs';   Units = @('N0', 'N1', 'N2', 'N3', 'N4', 'N5', 'N6', 'N7') }
        S = @{ Branch = 'y3-s-secure'; Units = @('S1', 'S2', 'S3', 'S4', 'S5') }
        A = @{ Branch = 'y3-a-apfs';   Units = @('A1', 'A2', 'A3', 'A4', 'A5', 'A6', 'A7') }
    }
    # Run in the main checkout once every lane is LANE-DONE (Z), or when Z hands off (Z2).
    Final     = @{ Units = @('Z', 'Z2', 'Z3'); Pane = 'F' }
    Effort    = @{
        F0 = 'medium'; F1 = 'high'; F2 = 'high'; F3 = 'high'; F4 = 'high'
        N0 = 'high'; N1 = 'high'; N2 = 'high'; N3 = 'high'; N4 = 'high'; N5 = 'high'; N6 = 'medium'; N7 = 'high'
        S1 = 'high'; S2 = 'high'; S3 = 'high'; S4 = 'high'; S5 = 'high'
        A1 = 'high'; A2 = 'high'; A3 = 'high'; A4 = 'high'; A5 = 'high'; A6 = 'high'; A7 = 'medium'
        Z = 'high'; Z2 = 'high'; Z3 = 'high'
    }
    # Units Julian wants on an Opus lead instead of Sonnet + advisor (y3-lanes.md "Model and advisor"). Empty = none.
    OpusUnits = @()

    # {lane} {lower} {unit} {doc} {progress} are filled in by launch.ps1.
    Prompts   = @{
        Unit   = 'Lane {lane} of {doc}. Do unit {unit} only. Read the Rules there, then {progress}/lane-{lower}.md if it exists, then your design''s §0, §1 and the sections your unit names. The design is approved: no process skills. Use the advisor at the moments the Rules name. Questions and reviews for Julian go through tools\lanes\ask.ps1 as the Rules say. End with your progress entry and its Open block, the hand-off block and the ordo status the Rules name.'
        Resume = 'The previous session of unit {unit} ended without a hand-off (a crash, a usage limit or a full context). Start with git status (in your worktree and in your sibling atlas-* worktree under Libraries\Rust, which may hold uncommitted work) and the last entry of {progress}/lane-{lower}.md: keep what is committed and what is uncommitted, finish what is missing, and do not redo work that is done.'
        Z      = 'Unit Z of {doc}. Read the Rules and the Unit Z section there, then the last entry of each {progress}/lane-*.md, and resolve every carried item listed below as the Unit Z section says. The design is approved: no process skills. Questions and reviews for Julian go through tools\lanes\ask.ps1. End with the hand-off block and the ordo status the Rules name.'
        Z3     = 'Unit Z3 of {doc} (the leftovers Julian ordered after Z2). Read the Rules and the Unit Z section there, then the Z and Z2 entries in {progress}/lane-z.md and the last entry of lane-n.md and lane-s.md. The design is approved: no process skills. Scope is what is really open (N7 is not held: its 0xFF $LogFile cause is fixed and its images are CLEAN with 0 event 55; all four lane branches are on dev). Do, in order: (a) the Windows-made resident file flag 0x0001 in a compressed folder, checked on a Windows-made VHD; (b) macOS compile of host_facts and mac_streams, and a platform-free AFP_AfpInfo 60-byte test; (c) the driven app passes, dark and light, on a scratch profile, pid-targeted, each followed by checker, ntfsfix and chkdsk on the image: NTFS copy-in, idle, delete, restore and empty, the BitLocker flow, the Permissions editor, the merged bin; (d) the fuzz targets whose code changed after their last Y3 run; (e) hand-check.md rows updated, and the docs preview only if site text changes. Out of scope, stays hand-check: bin 10k timing, $Q, journal cost, free-record probe, Mac runs. If (c) does not fit one session, ask for a Z4. Report each unit as verified or unverified. No commit may carry a Claude co-author trailer. End with your Open block, the hand-off block and the ordo status the Rules name.'
        Z2     = 'Unit Z2 of {doc} (the part of unit Z that Z handed off). Read the Rules and the Unit Z section there, then the Z entry in {progress}/lane-z.md. The design is approved: no process skills. End with your Open block (items only to hand-check, chkdsk or Julian), the hand-off block and the ordo status the Rules name.'
    }
}
