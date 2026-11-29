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

    LaneOrder = @('F', 'N', 'S', 'A')
    Lanes     = @{
        F = @{ Branch = 'y3-f-found';  Units = @('F0', 'F1', 'F2', 'F3', 'F4') }
        N = @{ Branch = 'y3-n-ntfs';   Units = @('N0', 'N1', 'N2', 'N3', 'N4', 'N5', 'N6') }
        S = @{ Branch = 'y3-s-secure'; Units = @('S1', 'S2', 'S3', 'S4') }
        A = @{ Branch = 'y3-a-apfs';   Units = @('A1', 'A2', 'A3', 'A4', 'A5', 'A6', 'A7') }
    }
    # Run in the main checkout once every lane is LANE-DONE (Z), or when Z hands off (Z2).
    Final     = @{ Units = @('Z', 'Z2'); Pane = 'F' }
    Effort    = @{
        F0 = 'medium'; F1 = 'high'; F2 = 'high'; F3 = 'high'; F4 = 'high'
        N0 = 'high'; N1 = 'high'; N2 = 'high'; N3 = 'high'; N4 = 'high'; N5 = 'high'; N6 = 'medium'
        S1 = 'high'; S2 = 'high'; S3 = 'high'; S4 = 'high'
        A1 = 'high'; A2 = 'high'; A3 = 'high'; A4 = 'high'; A5 = 'high'; A6 = 'high'; A7 = 'medium'
        Z = 'medium'; Z2 = 'medium'
    }
    # Units Julian wants on an Opus lead instead of Sonnet + advisor (y3-lanes.md "Model and advisor"). Empty = none.
    OpusUnits = @()

    # {lane} {lower} {unit} {doc} {progress} are filled in by launch.ps1.
    Prompts   = @{
        Unit   = 'Lane {lane} of {doc}. Do unit {unit} only. Read the Rules there, then {progress}/lane-{lower}.md if it exists, then your design''s §0, §1 and the sections your unit names. The design is approved: no process skills. Use the advisor at the moments the Rules name. Questions and reviews for Julian go through tools\lanes\ask.ps1 as the Rules say. End with your progress entry and its Open block, the hand-off block and the ordo status the Rules name.'
        Resume = 'The previous session of unit {unit} ended without a hand-off (a crash, a usage limit or a full context). Start with git status and the last entry of {progress}/lane-{lower}.md: keep what is committed, finish what is missing, and do not redo work that is done.'
        Z      = 'Unit Z of {doc}. Read the Rules and the Unit Z section there, then the last entry of each {progress}/lane-*.md, and resolve every carried item listed below as the Unit Z section says. The design is approved: no process skills. Questions and reviews for Julian go through tools\lanes\ask.ps1. End with the hand-off block and the ordo status the Rules name.'
        Z2     = 'Unit Z2 of {doc} (the part of unit Z that Z handed off). Read the Rules and the Unit Z section there, then the Z entry in {progress}/lane-z.md. The design is approved: no process skills. End with your Open block (items only to hand-check, chkdsk or Julian), the hand-off block and the ordo status the Rules name.'
    }
}
