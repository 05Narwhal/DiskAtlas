# Y5 plan for the lane tooling in tools/lanes-next (see its README, "Running on wmux"). Everything Y5-specific lives here.
@{
    Name      = 'y5'                       # session titles y5-h, y5-manager ...; worktrees .worktrees/y5-<lane>
    Title     = 'Y5'
    Repo      = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
    Data      = 'X:\disk-atlas-testing\y5-run'   # supervisor log, events, answers, state, heartbeat, sessions.json, status\
    PlanDoc   = '.claude/docs/y5-lanes.md'
    Progress  = '.claude/docs/y5-progress'
    Transport = 'wmux'                     # lanes and the manager run in wmux panes; accounts and the Qwen fallback are the supervisor's (profiles.json)
    Model     = 'sonnet'
    AdvisorModel = 'opus'                  # the tab names say "adv Opus"
    Manager   = @{ Model = 'sonnet'; Effort = 'medium'; Profile = 'main' }   # medium from 2026-12-15: it sorts events (technical vs Julian's) and drives the advisor
    Wmux      = @{ Slots = 6; CoordinatorRatio = 0.35; Watch = 'tab' }       # six lane panes (= MaxLanes); more lanes become tabs in the last pane
    Env       = @{ CARGO_BUILD_JOBS = '3' }  # six lanes on 24 threads
    MinFreeGB = 6
    DevBranch = 'dev'
    GateOwners = @('hand-check', 'check-win')

    # Two waves, six at a time (Julian, 2026-12-14). Wave 2 lanes wait for A1 (the capability matrix and gap list) and a free slot.
    MaxLanes  = 6

    # Queued for the admin runner after every planned sleep (sleep mode): restarts Windows audio, which sometimes dies on a wake (Julian's PC).
    AfterWake = 'tools/y5/fix-audio.ps1'

    Admin     = @{
        Allow      = @('tools/y5/*.ps1', 'X:/disk-atlas-testing/y5-*/*.ps1', 'tools/y4/check-win.ps1', 'tools/y3/check-ntfs.ps1')
        Roots      = @('X:\disk-atlas-testing')
        TimeoutMin = 90
    }

    LaneOrder = @('A', 'H', 'U', 'S', 'Q', 'R', 'N', 'L', 'F', 'V', 'W', 'T')
    Lanes     = @{
        A = @{ Branch = 'y5-a-audit';   Units = @('A1', 'A2', 'A3', 'A4', 'A5') }
        H = @{ Branch = 'y5-h-hop';     Units = @('H0', 'H1', 'H2', 'H3', 'H4') }
        U = @{ Branch = 'y5-u-ui';      Units = @('U1', 'U2', 'U3', 'U4') }
        S = @{ Branch = 'y5-s-sys';     Units = @('S1', 'S2', 'S3', 'S4', 'S5') }
        Q = @{ Branch = 'y5-q-quick';   Units = @('Q1', 'Q2', 'Q3', 'Q4') }
        R = @{ Branch = 'y5-r-formats'; Units = @('R1', 'R2', 'R3') }
        N = @{ Branch = 'y5-n-ntfs';    Units = @('N1', 'N2', 'N3', 'N4', 'N5'); Wave = 2; StartAfter = @('A1') }
        L = @{ Branch = 'y5-l-linux';   Units = @('L1', 'L2', 'L3', 'L4', 'L5'); Wave = 2; StartAfter = @('A1') }
        # F is the doc's "Lane M" (its units are M1..M3). Since 2026-12-16 the tooling no longer reserves the letter M (the manager's key is MGR),
        # so a lane may be called M or Y; F keeps its letter in this run only because its sessions, worktree and progress file already carry it.
        F = @{ Branch = 'y5-m-small';   Units = @('M1', 'M2', 'M3');             Wave = 2; StartAfter = @('A1') }
        V = @{ Branch = 'y5-v-layers';  Units = @('V1', 'V2', 'V3', 'V4');       Wave = 2; StartAfter = @('A1') }
        W = @{ Branch = 'y5-w-layers';  Units = @('W1', 'W2', 'W3', 'W4');       Wave = 2; StartAfter = @('A1') }
        # The Qwen tester (WMUX-PLAN section 7): drives a debug build through the test pipe on scratch data and writes bug reports to <Data>\bugs\.
        # It starts when the UI and quick-win lanes are done, so it tests their work too. The branch is never created (the hand-off gate counts a missing branch as on dev).
        T = @{ Branch = 'y5-t-tester';  Units = @('T1');                          Wave = 2; StartAfter = @('U4', 'Q4'); Profile = 'local' }
    }
    Final     = @{ Units = @('Z'); Pane = 'A' }

    # Units Qwen may take when both Claude accounts are spent (rule 2: nothing that touches an on-disk parser or writer, nothing in the GPUI app).
    # Y5 has no runner or tests unit: its tests sit inside engine units. Only the tester unit is eligible.
    Tags      = @{ T1 = 'tester' }
    Effort    = @{
        A1 = 'high'; A2 = 'high'; A3 = 'medium'; A4 = 'high'; A5 = 'medium'
        H0 = 'medium'; H1 = 'high'; H2 = 'high'; H3 = 'high'; H4 = 'medium'
        U1 = 'medium'; U2 = 'medium'; U3 = 'high'; U4 = 'high'
        S1 = 'high'; S2 = 'high'; S3 = 'high'; S4 = 'high'; S5 = 'medium'
        Q1 = 'medium'; Q2 = 'medium'; Q3 = 'medium'; Q4 = 'medium'
        R1 = 'high'; R2 = 'medium'; R3 = 'medium'
        N1 = 'high'; N2 = 'high'; N3 = 'high'; N4 = 'high'; N5 = 'high'
        L1 = 'high'; L2 = 'high'; L3 = 'high'; L4 = 'high'; L5 = 'high'
        M1 = 'high'; M2 = 'high'; M3 = 'high'
        V1 = 'high'; V2 = 'high'; V3 = 'high'; V4 = 'medium'
        W1 = 'high'; W2 = 'high'; W3 = 'high'; W4 = 'medium'
        T1 = 'medium'                        # Qwen has no effort setting; this is only for the tab name
        Z = 'high'
    }
    OpusUnits = @()

    # {lane} {lower} {unit} {doc} {progress} are filled in by launch.ps1.
    Prompts   = @{
        Unit   = 'Lane {lane} of {doc}. Do unit {unit} only. Read the Rules there, then {progress}/lane-{lower}.md if it exists, then your lane''s section and the files your unit names. The plan is approved: no process skills. Use the advisor only at the moments the plan names. Questions and reviews for Julian go through tools\lanes-next\ask.ps1 as the Rules say (never astera ask), each with -Category: technical (how to do it: ordering, merging, tooling, effort, which unit owns work; the manager settles it with the advisor), or creative (look, wording, UX, names), scope (add or drop a feature, unit or spec''d behaviour), bug (cause unclear, or data at risk), irreversible (push, publish, delete data, real disks, money), which are Julian''s; Julian may be away for hours, so never end your turn waiting for an answer to a non-blocking question: go on with the reversible rest of your unit; elevated work goes to the admin runner (ask.ps1 -Kind admin), never to Julian. Set your status with tools\lanes-next\status.ps1. No Claude co-author or session lines in any commit. First session of the lane: create the worktree with git worktree add .worktrees/y5-{lower} -b <your branch> dev. Exception, lane T (unit T1) only: you are the tester lane. Your brief is tools\lanes-next\tester-brief.md and docs\test-pipe.md, not a lane section; make no worktree and no branch, work from the main checkout, change no source file; your only repository file is your progress entry in {progress}/lane-t.md; bug reports go to <Data>\bugs\ as the brief says. End with your progress entry and its Open block, the hand-off block and the status the Rules name.'
        Resume = 'The previous session of unit {unit} ended without a hand-off (a crash, a usage limit or a full context). Start with git status (in your worktree and in your sibling atlas-* worktrees under Libraries\Rust, which may hold uncommitted work) and the last entry of {progress}/lane-{lower}.md: keep what is committed and what is uncommitted, finish what is missing, and do not redo work that is done.'
        Z      = 'Unit Z of {doc}. Read the Rules and the Unit Z section there, then the last entry of each {progress}/lane-*.md, resolve every Open item as the Unit Z section says, then its steps in order. The plan is approved: no process skills. Questions for Julian go through tools\lanes-next\ask.ps1; nothing is pushed or published before Julian answers. No Claude co-author or session lines in any commit. End with the hand-off block and the status the Rules name.'
    }
}
