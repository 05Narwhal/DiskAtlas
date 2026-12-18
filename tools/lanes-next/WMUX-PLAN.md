# Lanes on wmux, two Claude accounts and a local Qwen: plan (draft, 2026-12-16)

Status: proposal. Nothing below is built yet. Open questions are at the end.

## Decisions (Julian, 2026-12-16)

- **Plugins (corrected the same day, from measurements):** each session's startup prompt, measured in an empty folder, is 60.9k tokens with every plugin, 49.5k without ecc, 47.3k without vercel and 35.5k without ecc, vercel and geoai. Julian uses ecc and vercel in most projects, so both **stay on globally** for the Claude accounts. **geoai** is off globally and enabled per project. **vercel** is off in Disk Atlas (`.claude/settings.json`), which never uses it. The **Qwen profile** runs without ecc, vercel and geoai, because 61k tokens would take half of its 128k context before it does any work.
- **Switching accounts:** always a fresh session from the handoff, never `--resume`. This is the most token-efficient option. Section 3, step 3 changes to match.
- **Spec Kit:** used for new projects, and for the planning phase of new Disk Atlas plans (Y6 onward), so that Julian's ideas reach the lead as he means them. Each plan starts as a Spec Kit spec. The design docs and lanes are then derived from it.
- **App testing:** option A, the in-app test pipe. Its pros and cons were explained, and Julian confirmed (see section 7).
- **Manager:** Sonnet high with Opus as advisor, on account 1.
- **Quiet mode (changed 2026-12-17):** turns on automatically when a process on **Julian's list** (`quiet.json`) runs; no full-screen guessing. Two tiers: a heavy game (Minecraft, shaders) gives quiet, a light game (Geometry Dash, Supermarket) gives light. One command forces any mode.
- **Lanes:** a plan starts with 3 Claude lanes, 1 Qwen lane and 1 Qwen tester. The manager adds or retires lanes through `ctl.ps1` without restarting anything.
- **Seelen (changed 2026-12-17):** Julian places the wmux window himself, so nothing places it. Seelen's CLI (`slu` 2.8.11) cannot move a named window anyway: `slu virtual-desk send-to|move-to <direction>` acts on the active window only. The requirement that remains is that nothing the lanes start may come to the front or take focus. If anything other than wmux ever needs a workspace (the Disk Atlas window under test, step 7: solved by the cloak, `DISK_ATLAS_TEST_CLOAK=1`), ask Julian again and explain.

## Build order

1. **Profiles.** Share one `settings.json` across all three folders. Create `~/.claude-local` and its junctions. Add the usage statusline script. Turn on the lean plugin core. Remove the `~/.claude-accounts` and `astera-bak` leftovers, after showing Julian what is in them.
2. **llama-server.** (Done 2026-12-16; numbers in section 6.) `llama-start.ps1`, `llama-stop.ps1` and `llama.json`, on the CUDA build. A `local` profile session made a real tool call. The old `~/.claude-accounts` folder (with the `*.astera-bak-*` folders inside it) is deleted; the three `AppData\*\astera*` folders are not touched.
3. **wmux transport in `lanes.psm1`.** Panes targeted by surfaceId, the layout, tab names, locks, the `ctl` command queue with plan reload, and the `report-agent` asks.
   - **3a (done 2026-12-17):** surfaceId targeting with `panes.json`, the layout, tab names and the manager and supervisor locks. Notes in "Step 3a" at the end of section 4; `tools\lanes-next\test-wmux.ps1` checks it (44 checks, scratch plan, fake claude).
   - **3b (done 2026-12-17):** `ctl` lane commands with live plan reload (`add-lane`, `retire-lane`, `set-model`, `move`, `pause`, `resume`, `mode`), the wmux manager prompt, `ask.ps1` for the manager, and the sidebar asks (`blocked.ps1`). Notes in "Step 3b" at the end of section 4; `test-wmux.ps1` now has 115 checks.
4. **Supervisor.** (Done 2026-12-17, notes in "Step 4" at the end of section 4.) Account switching with a fresh start from the handoff, falling back to Qwen and returning to Claude, plus routing (Qwen gets only `runner`, `tests` and `tester` work).
5. **Quiet mode** (game lists, priorities, freeing VRAM). (Done 2026-12-17, notes in "Step 5" at the end of section 4. The Seelen placement was dropped: Julian places wmux himself.)
6. **`start.ps1` and `stop.ps1`.** (Done 2026-12-17, notes in "Step 6" at the end of section 4.) Then `README.md` and `manager.md`; the Astera and ordo paths are retired in the docs only (`manager-astera.md`, `start-all.ps1` marked deprecated), not in the code.
7. **Disk Atlas test pipe** (a lane task, behind a cargo feature), then the tester lane's brief. (Done 2026-12-17: the pipe is merged into `dev` (commit `a580d3ab`, not pushed); `cargo build -p disk-atlas --features test-driver --bin disk-atlas` builds and `tools\test-pipe\smoke.ps1` passes all six checks. Docs in `docs\test-pipe.md`; the tester lane's brief is `tester-brief.md`. Not done: no tester unit is in `plan.psd1` yet, and the first tester run has not happened.)
8. **Spec Kit CLI.** (Done 2026-12-17, notes in section 8.) Installed at v1.5.1; the "Y6 planning starts in Spec Kit" note is in `orchestration.md`.

## 1. What is already in place

- wmux is running (only by its full path: `...\wmux\resources\cli-bin\wmux`). It provides everything the lane tooling needs: `agent spawn --label --cwd --pane`, `rename-surface`, `read-screen`, `send` / `send-key`, `report-agent --blocked --choices`, `layout agents --coordinator-ratio`, workspaces and windows.
- `~/.claude` (main account) and `~/.claude-account-2` (second account). Junctions already share `agents`, `skills`, `plugins`, `projects` (so memory and session transcripts are shared too), `bridge-spawn` and `cc-plugin-buddy`. `CLAUDE.md`, `RTK.md` and `history.jsonl` are hardlinks.
- `settings.json` is a separate copy in each account. Today the only difference is `advisorModel`.
- TokenEconomizer keeps what it learns in `~/.tokeneconomizer`, outside both config folders, so every Claude Code session on this PC already shares it, whichever account it runs on.
- llama.cpp b13360 (WinGet), which serves the Anthropic Messages API (`/v1/messages`) natively. RTX 3080 Ti (12 GB), 64 GB RAM, 24 threads.
- `tools/lanes-next` already treats the transport as swappable (ordo, then Astera). wmux becomes a third transport. It is not a rewrite.
- Leftovers to clean up: `~/.claude-accounts/{main-account,secondary-account,secondary-account-2}` and the `*.astera-bak-*` folders.

## 2. The main idea: Qwen runs *inside* Claude Code

Qwen does not get its own agent framework. Each lane, Qwen lanes included, is the `claude` CLI started with a different config folder and environment:

| Profile | `CLAUDE_CONFIG_DIR` | Model source |
|---|---|---|
| `main` | `~/.claude` | account 1 |
| `alt` | `~/.claude-account-2` | account 2 |
| `local` | `~/.claude-local` (new, junctioned like account 2) | `ANTHROPIC_BASE_URL=http://127.0.0.1:8080`, a dummy `ANTHROPIC_AUTH_TOKEN`, every `ANTHROPIC_DEFAULT_*_MODEL` set to the Qwen alias, `CLAUDE_CODE_ATTRIBUTION_HEADER=0` so the prompt cache keeps working |

What this gets you:
- Qwen sees the same skills, agents, hooks, CLAUDE.md files, project memory, graphify, TokenEconomizer and lane protocol as both Claude accounts. Nothing has to be synced or translated.
- What one model learns (memory files, TokenEconomizer facts, ECC instincts in the shared folders) is there for the next one automatically.
- The manager sends text to every lane in the same way, whatever model runs it: "all models follow the manager" becomes one code path.

The real cost is the size of the system prompt. Every plugin's skill list goes into the prompt. With `ecc`, `vercel` and `geoai` loaded, that is tens of thousands of tokens. On Qwen, with its experts in system RAM, reading a prompt that large takes about a minute the first time. After that, llama-server's prompt cache handles it. On the Claude accounts it simply costs usage. (Question 1.)

`settings.json` becomes one shared file, hardlinked into all three folders. Per-profile differences go in as environment variables at launch, so the settings can no longer drift apart.

## 3. Switching accounts and falling back to Qwen

1. A statusline script, shared by all profiles, writes `rate_limits.five_hour` and `seven_day` (`used_percentage`, `resets_at`) for each profile to `<Data>\usage\<profile>.json`. Claude Code puts these fields in the statusline input for Pro and Max plans.
2. The supervisor reads those files. It also watches each lane's screen for the "limit reached" text, as a backup.
3. At 95 % or more of the five-hour window, or when the limit is hit, the supervisor (not the lane) does this:
   - tells the lane to write its handoff (the existing `## Open` block plus the resume prompt);
   - closes the session and starts a **fresh** one in the **same wmux pane** with the other account. Its first message is only the resume prompt and the handoff, so no long transcript is sent again (Julian's choice: token efficiency);
   - renames the tab, for example `[Y5-L] Sonnet · high · acct2`.
4. When both accounts are spent, the lane moves to the `local` profile. It starts a **fresh** session from the handoff, because a long Claude transcript would not fit in Qwen's context. Its tasks are routed down to work Qwen can do (section 5). When a window resets (`resets_at`), the supervisor moves Claude-class work back.
5. Weekly limits (`seven_day`) follow the same rule, so the plan does not drain account 1's week on a Monday.

Warning: running two consumer subscriptions in rotation to get past limits may conflict with Anthropic's terms. I have not checked that. Please read the current Consumer Terms yourself.

## 4. wmux as the control surface

**Layout (one wmux window, a "Y5" workspace, moved to Seelen workspace 3):**

```
+--------------------+----------------------------------+
| [Y5] Manager       |  [Y5-A] Sonnet · high            |
|                    +----------------+-----------------+
+--------------------+ [Y5-L] Sonnet  | [Y5-W] Qwen 3.6 |
| [Y5] Watch         |  · high        |                 |
+--------------------+----------------+-----------------+
```

`layout agents --coordinator-ratio 0.35` gives the left column to the manager and Watch, and lanes tile on the right. The admin runner stays a **hidden, elevated, separate process**, as it is now, with no pane. An elevated pane would mean an elevated wmux, and then every lane would run as admin.

**Names:** the manager is `[Y5] Manager`, Watch is `[Y5] Watch`, and lanes are `[Y5-<letter>] <Model> · <effort>[ · adv <model>][ · acct2]`. For example: `[Y5-L] Sonnet · high · adv Opus` and `[Y5-W] Qwen 3.6`. The tooling **never finds a pane by its title**. It stores each pane's wmux `surfaceId` in `<Data>\panes.json` and always targets that id. This removes the cause of the duplicate-manager bug for good: a lane called M can never be taken for the manager.

**One manager, one supervisor:** each takes a named lock (a mutex plus a pid file). A second start finds the live one and focuses its pane instead of opening another. The supervisor runs as a detached process, so it is no longer tied to the session that started it (the trap noted in memory).

**Changing lanes without a restart:** the supervisor reads a command queue (`<Data>\ctl\*.json`) that `ctl.ps1` writes, and it reloads `plan.psd1` when the file changes. Commands: `add-lane`, `retire-lane`, `set-model <lane> <profile/model/effort>`, `move <lane> <account>`, `pause` / `resume`, `mode fast|quiet`. The manager uses only `ctl.ps1`, so it never needs to restart anything.

**Asking you:** lane questions reach the manager. When the manager needs you, it raises `report-agent --blocked --choices` on its own pane, and you click the answer in the wmux sidebar. This **adds to** the manager's `AskUserQuestion` dialog (answerable from the phone through Remote Control, as on Astera); it does not replace it (see "Julian's decisions after 3b"). The plan's old wording "This replaces the Astera ask path" was wrong: the sidebar adds to the dialog.

### Step 3a: what was built and what the probes found (2026-12-17)

**Probed on wmux 1.98** (a scratch workspace, closed afterwards). These are facts the code stands on:
- `agent spawn` returns `{agentId, surfaceId}`, but `agent status` stays `running` after its command exits, so it cannot say whether a lane is alive.
- `send` types the text and does **not** press Enter; `send-key enter` does. `"` `&` `%` `^` `|` `<` `>` `·` `❯` all survive `send` then `read-screen`, and `rename-surface` keeps `·`. `read-screen` returns JSON (`.text`). `tree` shows each surface's `customTitle`; `list-surfaces` shows no titles.
- `layout agents --count N --anchor-surface S --workspace W` keeps `S` on the left (at the ratio) and returns `N` **new blank panes** with their surfaceIds. `agent spawn --pane P --replace-tab` replaces such a pane's surface with a new id, so an id must never be cached across calls.
- `new-workspace` does not take focus. **`split` and any `send`, `send-key`, `read-screen` without `--surface` act on the active workspace or the focused pane** (a probe split Julian's Disk Atlas Y5 workspace; I closed that pane). `Invoke-Wmux` therefore refuses them, and also `rename-surface`, `close-surface`, `focus-surface`, `select-workspace` and `close-workspace` without an id. An empty id in a restore call once left Y5 with no active workspace; the guard now makes that impossible.

**Design (all in `lanes.psm1`, section "the wmux transport"):**
- A wmux pane is a shell that stays at its prompt, so wmux works like **ordo**, not like Astera: the supervisor types `pwsh launch.ps1 ...` into the pane. `Test-FileStatus` (status in `<Data>\status`) is now separate from `Test-Astera` (sessions created from outside).
- `<Data>\panes.json`: `workspace`, `panes { name: surface, pane, title, profile, opened }`, `slots [ pane, surface, name ]`. Read fresh on every call, written under a mutex, tmp then move. There is **no lookup by title**: a surface that is gone is a dead lane and gets a new slot (`Open-WmuxPane`).
- Liveness: the surface is in `list-surfaces`, and `launch.ps1` has written `<Data>\running\<pane>.json` (its own pid) which names a live pwsh: `node`, else `shell`.
- Layout: `Initialize-WmuxWorkspace` (idempotent) makes a workspace `[Y5] Lanes` with the manager as the anchor (`plan.Wmux.CoordinatorRatio`, default 0.35) and `plan.Wmux.Slots` (default `MaxLanes`, else the lane count) blank lane panes to its right. A lane added with no slot left gets a tab in the last slot's pane. **Deviation from the picture in this section:** the CLI cannot split one named pane, so Watch is a **tab in the manager's pane** (`plan.Wmux.Watch = 'tab'`, default) or a full-width bottom row (`'row'`, which takes half the height).
- Tab names: `Get-WmuxTitle` gives `[Y5] Manager`, `[Y5] Watch`, `[Y5-L] Sonnet · high · adv Opus`, `[Y5-L] Sonnet · high · acct2`, `[Y5-W] Qwen 3.6` (profile label from `profiles.json`; the advisor from `plan.AdvisorModel`). `launch.ps1` sets it in the pane. `Get-SessionTitle` and `Get-PaneOfTitle` are unchanged, because `roll-rescue.ps1` uses them.
- Locks: `Enter-LaneLock` (a named mutex the caller holds for its life; abandoned = free). The manager's is `disk-atlas-lanes-<plan>-manager`, held by `launch.ps1 -Lane MGR` while claude runs; a second start shows the live manager's tab (`Show-WmuxPane`) and exits 0. The supervisor's is the name `supervise.ps1` always used (`disk-atlas-super-<plan>`), now taken through the same function; `Start-SupervisorProcess` also drops `WMUX_SURFACE_ID`.
- `launch.ps1`: new `-Profile main|alt|local` (sets `CLAUDE_CONFIG_DIR`; a local profile gets no `--effort` and no `--remote-control`). The wmux manager branch reads `manager.md` from `$PSScriptRoot` and does **not** set `CLAUDE_CODE_DISABLE_ADVISOR_TOOL` (the ordo branch's two latent faults, left as they are for ordo).
- Not touched on purpose: `supervise.ps1` still takes its Astera-only paths for guardian, rescuer and manager recreation (`$ast`); `start-all.ps1` refuses a wmux plan until `start.ps1` (step 6).

**Not verified (the test uses a fake claude at a pwsh prompt):** none of this has run against a real Claude Code TUI, and the supervisor depends on it: that text, 250 ms, then `send-key enter` submits; that multi-line text is handled; that `/exit` and Esc work; and that `Test-PaneIdle` and `patterns.psd1` match `read-screen` output. Check it with the `local` profile (`llama-start.ps1` called in-process, never piped; no game running) before step 4.

**Open for 3b (all closed by 3b below, except the last):** the wmux manager's first prompt lacked the `pane.ps1` instructions; `ask.ps1` fell back to `$env:ORDO_PANE` for the manager; `Start-Launch` passed no `-Profile`; a wmux plan needs `AdvisorModel = 'opus'` or "· adv Opus" never appears in a tab name (the Y5 plan has none: **still true, set it when the plan is moved to wmux**).

**For 3b and 4:** the profile of a lane is in `panes.json` (`panes.<name>.profile`, written by nothing yet) and in the run file; step 4 switches it by typing a fresh `launch.ps1 -Profile ...` after `/exit`. Known limit: `send` text containing a literal `--surface <x>` is eaten by the CLI's flag parser.

### Step 3b: what was built and what the real TUI showed (2026-12-17)

**Built** (`test-wmux.ps1`: 115 checks, 71 of them new; scratch plan, fake claude, `supervise.ps1 -Once` and one live hidden supervisor):
- **Overlay lane keys** in `plan.overlay.json`: `lanes` (letter, branch, units), `retired`, `laneModel` (letter: model, profile). `Merge-PlanOverlay` applies them, so every script and the running supervisor see a new lane after one poll. A retired lane leaves `LaneOrder` and joins `Skip` and `Retired`. `Sync-Plan` logs "lanes added / retired / lane models".
- **`ctl.ps1`** (header documents each): `add-lane` (one letter A-Y never used, new unit ids, `-Branch`, `-Note` = its scope because the plan document has no section for it, started at once unless `-NoStart`), `retire-lane` (refused while a unit is in flight unless `-Force`; the supervisor ends the session with the `/exit` ladder, frees the pane with `Remove-WmuxPane`, titles it "free", forgets its state; the next `add-lane` takes the pane), `set-model` (model, profile, effort; applies at the next launch), `move` (profile, then a restart with the resume prompt), `pause` / `resume` (a lane or `all`: no nudge, restart, hand-off launch, wave start or final unit; a running turn goes on), `mode auto|fast|quiet` (only the run option; behaviour is step 5). `-Status` shows PAUSED, profile, retiring and retired.
- **Model precedence** (`Get-LaneLaunchSettings`): `set-model`, then `OpusUnits`, then `Lanes.<X>.Model`, then the plan's `Model`; profile: `set-model`/`move`, then `Lanes.<X>.Profile`. `launch.ps1` resolves both itself (so `Start-Launch` needs no `-Profile`), writes the profile into `panes.json`, and a wmux lane prompt now starts with a line that maps `ordo status "X"` to `status.ps1`.
- **Manager**: `Get-WmuxManagerPrompt` (pane.ps1 instead of the ordo MCP tools, `ctl.ps1`, `blocked.ps1`); `ask.ps1` finds the manager's pane from `DISK_ATLAS_PANE` or lane `MGR`.
- **Sidebar asks**: `blocked.ps1 -Text -Options [-Recommend] [-Event] [-Keys]`, `-Clear`, `-Show`, over `report-agent --blocked --choices`. `Invoke-Wmux` now refuses `report-agent`, `answer-agent`, `agent-state` and the other agent verbs without `--surface`.
- **Fix**: `Test-PhaseUnit` was case-insensitive (`x1` passed); it is `-cmatch` now (also tightens `add-unit`).

**Real Claude Code TUI, local profile (Qwen), scratch folder:**
- Works: `launch.ps1 -Profile local` starts a session (no `--effort`, no `--remote-control`); `send` + 250 ms + Enter submits; a multi-line `send` is one message; `Get-PaneKind` gives `running` while a turn runs and `idle` after; Esc interrupts a turn; first READY took 66 s (58 s of it thinking).
- **Trust dialog**: a folder the profile has not seen shows "Do you trust this folder", **with "No, exit" pre-selected**, and `Get-PaneKind` calls it `idle`. An Enter, or a nudge, quits the session. A new lane's worktree is untrusted on its first launch. Step 4 must detect "Yes, I trust this folder" and send Down, Enter (or the worktree must be trusted beforehand).
- **A sidebar `text` choice ending in CR is only typed, not submitted** (the TUI takes it as a paste); the line then joins the next message. Use `-Keys` (number keys, which the manager prompt already says) for AskUserQuestion dialogs. **Not verified:** that a number key answers a real AskUserQuestion dialog.
- **After Esc the interrupted prompt returns to the input box**, so a following `/exit` is appended to it and submitted as a message, and the session does not exit. `Step-Pending` / `Step-Retiring` send Esc then `/exit`: step 4 must clear the box first. **Not found yet:** which key clears it (Ctrl+U, Ctrl+C and Esc were to be tried; the second experiment's detection failed and it was not repeated). `/exit` on an idle, empty box was not re-tested.
- The checks used a `llama-server` started with `-NCpuMoe 34 -Parallel 1 -Ctx 65536` (9.0 GB VRAM in total with the desktop's 2.7 GB; the measured 30 / 2 slots would have needed 10.2 GB). It was stopped afterwards.

**Open for step 4:** the trust dialog, the box-clearing key before `/exit`, `Get-PaneKind` for the trust dialog, a wmux plan needs `AdvisorModel`, and nothing yet writes the usage files the account switch reads. **Open for step 6:** `manager.md` still describes ordo and Astera.

**Incident:** at about 17:00 on 2026-12-17 wmux's "Disk Atlas Y5" workspace disappeared (last auto-save: `%APPDATA%\wmux\sessions\saved\Auto-save 2026-12-17 16-56.json`). The probes and tests only closed workspace ids they had created, but the cause is not proven.

### Julian's decisions after 3b (2026-12-17; they shape steps 4 to 6)

1. **Questions are also answered from the phone (Remote Control), as on Astera.** The manager is started with `--remote-control`, so its `AskUserQuestion` dialog (options, recommendation first, `away=off`) is answerable from the claude.ai / Claude app session. That stays the primary path. The sidebar buttons (`blocked.ps1 -Keys`) are an extra for when he sits at the PC; they must never replace the dialog. Nothing in step 4 may depend on the sidebar. Open: the plan's old line "This replaces the Astera ask path" in section 4 is wrong and is to be read as "adds to".
2. **Qwen only takes work it can do.** Qwen is used only when both Claude accounts are spent, and only for work that qualifies (`runner`, `tests`, `tester`; never engine work, rule 2). If the next unit is too complex for it, it is **not** sent: the supervisor picks other Qwen-eligible work if there is any. If there is none:
   - started with `-Sleep`: the PC goes to sleep and is woken when the first session window resets (the existing `sleep-pc.ps1` / `AUTONOMY-AND-SLEEP.md` chain);
   - started without `-Sleep`: the lanes are **paused** (`ctl pause all`, state kept) and continue when a window resets. No sleep.
   Qwen never gets a Claude-class unit "because nothing else is left".
   **Eligibility is a tag on each unit in the plan** (`runner`, `tests` or `tester`); untagged work only ever runs on Claude (Julian's answer, 2026-12-17). **Resuming is automatic**: when a window resets the supervisor un-pauses the lanes itself, **but every resumed lane starts as a fresh Claude Code session** (a clean terminal, no `--resume`, no old transcript) whose first message is the continuation prompt plus the lane's progress entry and Open block from the hand-off, so a new session never carries the old one's context. The same rule applies to the account switch and the Qwen fallback in section 3.
3. **Two layout profiles, chosen in the plan (`Wmux.Layout`) and changeable** (3a builds one fixed layout with `layout agents`; this replaces it in step 6, or in step 4 if cheaper):
   - **`wide-watch`** (confirmed by Julian): **4 windows at most**. Top row, 3 columns: the manager (left) and **2 lane windows**. Bottom: **one wide window** holding the progress `-Watch`, the admin runner log and the supervisor log (as tabs or stacked output). More than 2 lanes become **tabs inside the 2 lane windows**; the manager and the watch window never get lane tabs. (This is what 3a's "no slot left: a tab in the last slot's pane" already does, with a per-window rule for which window takes the next tab.)
   - **`grid6`**: a plain 3 x 2 grid: manager top left, Watch bottom left, the other 4 squares are lanes (more lanes: tabs in them).
   Not yet checked: whether the wmux CLI can build either (`layout grid --count N --anchor-surface`, `layout agents --coordinator-ratio`, `new-surface`; there is no split of a named pane, see the 3a notes), and a merged cell may need a different trick (a tab group).

### Step 4: the supervisor (2026-12-17)

**Real Claude Code TUI, local profile, scratch workspace (what step 4 stands on):**
- `/exit` on an empty, idle box: the pane is at its shell within 1 s and `running\<pane>.json` is gone.
- After Esc the interrupted prompt comes back into the box, wrapped over rows (623 characters in the probe). **Ctrl+C on a non-empty box clears all of it in one key; Ctrl+U clears one visual row per press.** Ctrl+C on an empty box showed nothing, but is never sent (it may arm "press again to exit"). `send-key` takes the key and a flag: `send-key c --ctrl --surface <id>` (not `ctrl+c`).
- The box is the lines between the last two horizontal rules; its first row starts with `> `. A live box is the last thing on the screen.
- **Trust dialog:** no number keys; "No, exit" pre-selected; **Down, Enter** picks Yes. Trusting the repository once covers every worktree under it (a second worktree started with no dialog), so each profile needs the dialog answered once per repo, and the supervisor does it.
- **Compaction on the local profile (fixed 2026-12-18):** `CLAUDE_CODE_AUTO_COMPACT_WINDOW=60000` was clamped to Claude Code's 100k minimum (`effectiveWindow=80000`, window minus a 20k reserve), so a 64k slot overflowed before the session compacted. `profiles.json` now sets `CLAUDE_CODE_MAX_CONTEXT_TOKENS=64000` instead (the real slot size; Claude Code assumes 1M for the unknown model `qwen3.6`): `effectiveWindow=44000`, no warning, checked with `claude -p` on a live server. `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` had no effect. If the slot size changes, change this value with it (Ctx / Parallel in `llama.json`).

**Built** (`test-wmux.ps1`, see its last sections):
- `patterns.psd1` `Trust` and a `trust` kind in `Get-PaneKind` (before `permission`); `Wait-PaneIdle` and `Test-PaneIdle` no longer call the trust screen idle. `Get-PaneBoxText`, `Clear-PaneBox` (Ctrl+C, Ctrl+C, then Ctrl+U per row; refuses in a permission or trust dialog), `Send-PaneCommand` and the supervisor's `SendCmd` for every `/exit`, `/clear` and `/compact` on wmux. `Resolve-TrustDialog` (Down until the cursor is on Yes, then Enter), called from the lane loop in the first 10 minutes of a session and later when the kind shows up.
- **Usage:** the statusline wrapper already existed (`~/.claude/scripts/lane-usage.mjs`, step 1) and writes `%LOCALAPPDATA%\claude-lanes\usage\<config folder name>.json` (`.claude.json`, `.claude-account-2.json`, `.claude-local.json`; local has `rate_limits: null`). `Get-ProfileState` reads it: an account is **full** at 95 % (`plan.Accounts.SwitchAtPercent`) in either window until that window's `resets_at`; a `resets_at` in the past counts as 0 %; a limit banner on a lane is recorded in `<Data>\limits.json`; `simulate-full` makes every Claude account full; no file means not full. `Get-AccountsFullUntil` has a wmux branch (the Astera one failed open here, so `Test-AccountsHeld` and `Step-Sleep` never triggered).
- **Where a launch runs** (`Select-LaneProfile`, called by `Restart-Unit` at every launch, passed to `launch.ps1 -Profile`): the lane's own profile if it is a Claude account with room, else the other Claude accounts (main first), else the local profile **only for a unit tagged `runner`, `tests` or `tester`** (plan key `Tags = @{ 'R3' = 'runner' }`; untagged is Claude only), only when the server answers and a slot is free (`llama.json` `Parallel`), else nowhere. A lane **set** to the local profile (plan `Lanes.X.Profile`, `ctl move`, `set-model`) stays there: the tag limits only the automatic fallback. Because it is decided at every launch, a lane that was on Qwen goes back to Claude at its next hand-off, never mid-unit.
- **Nowhere to go:** the lane is paused (`ps.pausedFor = 'accounts'`, the launch kept in `ps.held`), one `info` event, and `Step-Accounts` starts it again **by itself, as a fresh session** (`launch.ps1 -Resume`: the resume prompt plus the unit's last progress entry, 5000 characters at most; never `--resume`) when an account frees up. With `-Sleep`, `Step-Sleep` now sleeps through it (a paused lane does not block, a still-running turn does). Without it the lanes just wait.
- **Switching a running lane** (`Step-Accounts`): its account is full -> the lane is asked once to write its progress entry and commit, and when its turn has ended (30 s idle) or after 5 minutes the session is closed with the `/exit` ladder and a fresh one starts on the account `Select-LaneProfile` names. A limit that is already hit skips the ask. A lane with no recorded profile counts as the source profile.
- **Limit banner on wmux:** the old branch waited and typed `continue`; now it is only recorded (`Set-ProfileLimit`) and `Step-Accounts` moves the lane. A banner that outlives its recorded reset gets one `continue` every 10 minutes.
- **Local server:** `Get-LlamaOk` starts `llama-start.ps1` only when the run's mode is **`fast`**; in `auto` (no game detection until step 5) and `quiet` it only logs that Qwen work is waiting.
- Test hooks: `LANES_USAGE_DIR`, `LANES_PROFILES` (a scratch profiles file), `LANES_LLAMA_OK`.

**Interpretation to confirm:** "the supervisor picks other Qwen-eligible work" is implemented per lane: each lane's **next** unit is judged; a tagged one runs on Qwen, an untagged one pauses that lane. No unit is moved between lanes or reordered, so no worktree or dependency is touched.

**Not done / for Julian or later steps:** the plan needs `AdvisorModel = 'opus'` and `Tags` for its runner and test units when it moves to wmux; `ctl add-unit` has no tag option yet; the trust answer is not pre-written into `.claude.json` (a running session rewrites that file); quiet mode and game detection are step 5; `manager.md` is step 6.

### Step 6: start.ps1, stop.ps1, manager.md, README (2026-12-17)

Julian's answers before building: the **3a layout** stays (the `wide-watch` / `grid6` profiles are a later task); the Astera and ordo code is **kept**, only the docs retire it; `tools\y5\plan.psd1` is **not** switched to wmux here; self-healing is "run `start.ps1` again" (no guardian, no wmux `Step-Manager`).

**Built** (`test-start.ps1`, a scratch plan `st`, fake claude, no Admin block, `-KeepLlama`):
- **`start.ps1 -Plan <file> [-Fresh|-Resume|-Units] [-Mode] [-NoAdmin] [-NoFocus]`**: the lane map, `-Resume` and wave rules are copied from `start-all.ps1` (which stays as it is, with a new error message for a wmux plan). Order: wmux must answer; `-Fresh` archive (refused while a supervisor runs); `Set-RunOption mode`; the admin runner when the plan has `Admin`; `Initialize-WmuxWorkspace`; the **manager** (typed only when its tab reads `shell`, then it waits for `node`); the **Watch** tab (`launch.ps1 -Lane W!`, new: it writes a run file, so a second start cannot type into the dashboard); one **`restart` command per lane**, written **before** a new supervisor starts (one that came up first would start the first-wave lanes of a `MaxLanes` / `StartAfter` plan itself, and a command queued meanwhile would restart them); the hidden **supervisor** (lock check first), which applies the commands within its first poll, so the supervisor's `Restart-Unit` opens the pane and `Select-LaneProfile` applies the account and Qwen-tag rules. A supervisor that already runs keeps its lanes (`-Units` restarts one). It does not call `Set-ActivePlanPath` (that pointer belongs to the live Astera sessions) and does not start `llama-server` (`Get-LlamaOk` does it in `fast` mode when Qwen work waits).
- **`stop.ps1 -Plan <file> [-KeepLlama]`**: the supervisor first (pid file plus `Test-PidAlive`), then each live pane (Watch gets `q`; a running turn gets Esc; then `Send-PaneCommand '/exit'`), `llama-stop.ps1` in-process, `Stop-AdminRunner`. The workspace stays open. Nothing is killed by name.
- **Fix in `supervise.ps1`**: `restart` was refused ("unknown pane") for a lane with no state yet, which is every lane on a fresh run; a lane pane of the plan is now accepted and `Get-Ps` creates its state.
- `manager.md` is wmux-only (the sidebar buttons **add to** `AskUserQuestion`, never replace it, Julian's decision 1; accounts and Qwen are the supervisor's; the lane commands of `ctl.ps1`). The old text is `manager-astera.md`, which `launch.ps1`'s Astera branch reads. The README starts with "Running on wmux" and lists what a plan needs (`Transport`, `AdvisorModel`, `Tags`, `Wmux`, `Manager.Profile`).

**Not done:** `wide-watch` / `grid6`; self-healing (guardian, rescuer and `Step-Manager` are still Astera-only; on wmux only the lane relaunch and the manager retype at a shell prompt work); Seelen placement and quiet mode (step 5); the Y5 plan file (it needs `Transport = 'wmux'`, `AdvisorModel`, `Tags`, `Manager.Profile`: Julian's call which units are `runner`, `tests`, `tester`); the first run against the real Claude Code TUI for the manager (the test uses a fake `claude`).

### Step 5: quiet mode (2026-12-17)

Julian's answers: detection is **his list only** (no full-screen guessing); he places wmux himself (no Seelen code); leave delay 5 minutes. He named Minecraft as the heavy game (shaders) and Geometry Dash and Supermarket Simulator as light ones, and allowed reading his files to find the executables.

**Built** (`test-wmux.ps1`, last section; 177 checks now; `test-start.ps1` still 21):
- **`quiet.json`** (editable, read every poll; test override `LANES_QUIET_CONFIG`): `Quiet` = `Minecraft.Windows` (Bedrock) and `{ javaw, CommandLine: --accesstoken }` (Java: only a `javaw` whose command line has that text. The first try used "minecraft" and **matched real launcher processes** on Julian's PC, ATLauncher and a Dawn helper whose path contains `minecraft`, so quiet mode came on with no game running. `--accessToken` is passed by every launcher to the client and is on neither a launcher nor a server. Checked against Julian's running Java client on 2026-12-17 (`net.minecraft.client.main.Main`, started by Dawn): it was the only match. Bedrock (`Minecraft.Windows`), Geometry Dash and Supermarket were not running, so those entries are checked only by name); `Light` = `GeometryDash`, `Supermarket Together` (the installed Steam title), `Supermarket Simulator`. `LeaveMinutes` 5, `QuietJobs` 6, `LightJobs` 12. Names are matched without `.exe` and case.
- **`lanes.psm1`:** `Get-QuietConfig`, `Get-GameMatches` (one process list, command lines read only for entries that need them), `Resolve-ModeTarget`, `Update-ModeState` (heavier at once; lighter only `LeaveMinutes` after the last sighting at that weight; a forced mode applies at once), `Test-QuietHold` / `Test-LocalProfile`, `Write-ModeFile` / `Read-ModeFile` (`<Data>\mode.json`: `mode`, `jobs`, `since`, `seenAt`, `games`), `Set-LaunchMode`, `Get-LaneRoots`, `Get-DescendantPids`, `Set-TreePriority`. The option `mode` gained `light`.
- **`supervise.ps1`, `Step-Mode`** (before `Step-Accounts` in every poll): effective mode, log line, an `info` event, `mode.json`; priorities of the trees of every `running\*.json` pid (down to BelowNormal on entering light or quiet, back to Normal in fast); the **tester units** (light and quiet) and the **local-profile lanes** (quiet) are asked out with the `/exit` ladder and paused (`pausedFor = 'quiet'`, the launch kept in `ps.held`); `llama-stop.ps1` runs in-process once those sessions are out (or after 90 s); when the mode allows it again a quiet-paused lane starts as a fresh session through `Restart-Unit`. A lane paused with `ctl pause` is never resumed by it. `Get-LlamaOk` reports the server down in quiet mode, starts it only in fast mode (so `auto` with no game now behaves like fast), and `Restart-Unit` refuses to launch a held unit. `Get-SleepBlocker` keeps the PC awake while a listed game runs. A restarted supervisor continues from `mode.json`.
- **`launch.ps1`:** `Set-LaunchMode` lowers its own priority and sets `CARGO_BUILD_JOBS` in light and quiet, so claude and every cargo under it inherit both.
- **`ctl.ps1`:** `mode` accepts `light`; `-Status` shows `Mode: option ..., effective ...`.
- Test hooks: `LANES_QUIET_CONFIG`, `LANES_LLAMA_STOP_DRY` (log instead of stopping the server).

**Measured, not assumed (scratch pwsh processes):** a child created after its parent was set to BelowNormal inherits BelowNormal; a child that already existed does not change. That is why the supervisor walks the existing trees at a transition and `launch.ps1` lowers new sessions itself.

**Limits:** `CARGO_BUILD_JOBS` reaches only sessions launched after the change (a session launched in quiet keeps -j6 until its next hand-off); priority is what protects the game. A Qwen turn that is running when the server stops ends with an API error; its last committed progress entry carries on. A Minecraft **server** (Julian runs one: `java.exe -jar fabric-server-launch.jar`, 8 GB) is not matched, although it uses RAM and CPU. The automatic test runs detection against scratch processes only (and never against Julian's real lists: the suite sets an empty list, because a real Minecraft run changed its results once).

**More limits:** a lane held for a mode gets `/exit` at once; unlike the account switch it is not first asked to write its progress entry and commit (no tester units exist before step 7: decide then, for a Claude-run tester in light mode). A manager relaunched during quiet runs at Normal priority until the next transition (`Set-LaunchMode` is only in the lane branch of `launch.ps1`). Unlisted games get no protection, and in `auto` with none listed the model is loaded when Qwen work waits: add the exe to `quiet.json` or force `ctl.ps1 -Do mode -Value quiet`.

**Not done / open:** (the window of the Disk Atlas build under test, step 7, is handled by the test pipe's cloak: no placement is needed.) A session that ignores `/exit` for 90 s keeps running while its lane is marked paused.

**Order of what is left (so Y5 can start soonest):** 6 first (a minimal `start.ps1`/`stop.ps1`, `manager.md`, then README), because it is the only one that needs 4 and starts everything. 8 (Spec Kit) and 7 (the test pipe, a normal Disk Atlas lane task) touch nothing in `tools\lanes-next`, so they can run in other sessions at the same time. 5 edits `supervise.ps1` and `lanes.psm1` like 6 does, so it follows 6 (done: see "Step 5"; note that `auto` with no listed game now behaves like `fast`, so the supervisor loads llama-server by itself when Qwen work waits).

## 5. Who does what

| Work | Model |
|---|---|
| Manager: briefs, review, merges, routing | Claude account 1, Opus or Sonnet + advisor |
| Engine work (writers, B-trees, hostile-byte parsers, journal) and reviews of engine changes | Claude Sonnet high + Opus advisor, on either account. **Never Qwen.** Rule 2 errors are silent corruption. |
| GPUI and standard features | Claude Sonnet |
| `haiku-runner` work: renames, headers, lint and fmt fixes, running checks and reporting, docs tables, fixtures, seed files, `cargo check` loops, log triage | **Qwen** |
| Tests for code that already exists (the lean policy's few tests on hostile input), with Claude reviewing the diff | Qwen drafts, Claude reviews |
| Exploratory testing of the running app, and bug reports | Qwen tester lane (section 7) |

The manager sends a Qwen lane only tasks the brief template marks as `runner` or `tests`. Qwen's diffs go through the normal review gate before they merge.

## 6. Hardware (RTX 3080 Ti 12 GB, 64 GB RAM)

**Model:** Qwen3.6-35B-A3B as the only local model: the Unsloth `UD-Q4_K_M` GGUF (20.6 GiB; this is the file Julian downloaded, not the XL or MTP variant), at `C:\Users\Julian\Downloads\Models\unsloth\Qwen3.6-35B-A3B-GGUF`.

**Backend: CUDA, not the WinGet build.** The WinGet llama.cpp is a Vulkan build and was unusable here. Use the CUDA 12.4 build in `C:\Users\Julian\llama-cuda-b13385\bin` (release b13385). The 12.4 build runs on any newer driver, so the installed driver 617.14 (CUDA 13.4) needs no update.

```
llama-server -m ...UD-Q4_K_M.gguf --alias qwen3.6 --no-mmproj \
  -ngl 99 --n-cpu-moe 30 -c 131072 --parallel 2 --fit off \
  -fa on --cache-type-k q8_0 --cache-type-v q8_0 \
  --jinja --host 127.0.0.1 --port 8080 --threads 12
```

`llama-start.ps1` and `llama-stop.ps1` run it; the settings are in `llama.json` (2026-12-16).

**Measured (RTX 3080 Ti 12 GB, CUDA, a 3.2k-token prompt; VRAM is the whole GPU, desktop included, about 1.7 GB):**

| `--n-cpu-moe` | context | VRAM | prompt | generation |
|---|---|---|---|---|
| 24 | 32k, 1 slot | 11.6 GB | 299 t/s | 29.6 t/s |
| 24 | 64k, 1 slot | 11.8 GB | 219 t/s | 18.3 t/s |
| 24 | 2 x 64k | 12.0 GB | 32 t/s | 6.9 t/s (at the VRAM ceiling) |
| **30** | **2 x 64k** | **10.2 GB** | **256 t/s** | **23.5 t/s** |
| 36 | 2 x 64k | 7.4 GB | 217 t/s | 24.2 t/s |

Traps found on the way:
- **VRAM near 12 GB is a cliff, not a limit.** The context buffers are what fill it, so the layer split that is best in `llama-bench` (24) is wrong for a server with 128k of context. Leave about 2 GB free.
- **`--fit` is on by default in the server** and grows its allocation to the VRAM that is free; `--fit off` is needed. `llama-bench` does not use it.
- **Each slot is 64k** (`kv_unified` is off), not 128k. The local profile sets `CLAUDE_CODE_MAX_CONTEXT_TOKENS=64000` (Claude Code reports a 1,000,000-token window for `qwen3.6` and would never compact; `AUTO_COMPACT_WINDOW` cannot go below 100k, see Step 4). Keep it equal to `Ctx` / `Parallel`.
- **A script must not pipe the output of `llama-start.ps1`** (`| Out-Null`, `*> $null` through a child `pwsh`): the server inherits the pipe and the caller waits forever. Call it in-process.

**Local profile check (2026-12-16):** `CLAUDE_CONFIG_DIR=~/.claude-local claude -p` made a real `Write` tool call and the file existed with the right content, in 62 s. The startup prompt is about 11.7k tokens. Turn 2 re-read 51 tokens, so llama-server's prompt cache works (no full re-processing). Qwen wrote to a path outside the working folder when it was not given an absolute path, so a Qwen lane's brief must name absolute paths. Two slots give two Qwen lanes on one copy of the weights: the coding lane and the tester.

Open: the 11.7k-token startup prompt is the local profile's, with ecc, vercel and geoai off. A lane with project files and a long task will fill a 64k slot faster than a Claude lane fills its window.

**RAM budget, the real limit:** Qwen about 24 GB, each Rust worktree build 4 to 8 GB at link time, and rust-analyzer 3 to 6 GB per worktree. Three Claude lanes, two Qwen slots and Disk Atlas under test fit. More than that does not, unless builds share `CARGO_TARGET_DIR` per lane group and rust-analyzer is turned off in runner lanes.

**No second large model.** Qwen3-Coder-Next (80B-A3B, about 52 GB) is stronger at agentic coding, but it cannot live alongside the builds in 64 GB. Gemma 4 12B fits in VRAM and is quick, but it is weaker than Qwen3.6 at tool calling. If you ever want one, a small vision model for the tester only is the useful extra, not a second coder.

**Modes:**
- `fast` (default): everything runs, cargo uses all cores, llama-server stays loaded.
- `light` (a light game runs): the lanes run at `BelowNormal` and new sessions get `CARGO_BUILD_JOBS=12`; the server stays loaded; tester lanes pause.
- `quiet` (a heavy game runs): as light with `CARGO_BUILD_JOBS=6`, and llama-server stops, so VRAM is freed; Qwen lanes pause too, Claude lanes keep going.
- The run option `mode` is `auto | fast | light | quiet`; `ctl.ps1 -Do mode -Value <m>` sets it. `auto` follows `quiet.json` (Julian's lists); the rest force the mode.

## 7. Testing without taking your mouse

Playwright cannot drive Disk Atlas: GPUI draws its own pixels, and there is no DOM for it to work on. Windows also has a single cursor per login session, and Seelen workspaces do not change that. The options:

- **A. In-app test driver (recommended).** A debug-only command pipe in Disk Atlas (`\\.\pipe\disk-atlas-test`). It accepts actions (open a path, select, run a menu command, type into the search box), reports UI state as JSON, and captures the window with PrintWindow, which already works without focus. It needs no cursor and no focus, works on a hidden workspace, and is quick. The cost is one app-side task, done by a Claude lane, with the pipe compiled only behind a `test-driver` feature.
  - Pros: your mouse and keyboard are never touched; that is the point of this option. It runs on a hidden workspace while you browse or game. It is deterministic (it waits on app state, not on sleeps and pixel guesses) and quick. Several testers can run at once. Claude lanes can use it for their own UI checks too, which meets the "verified by screenshot" rule without driving your desktop.
  - Cons: it does not exercise real OS input, so hover, drag and drop, the native file dialogs, IME and Explorer integration still need a pass with real input (yours, or a quick final pass at the end). It adds feature-gated code to the app, which has to keep up as the UI changes. Building it is one Claude lane task. One risk to check first: PrintWindow can return a black frame for a GPU window that is minimised or cloaked by Seelen on another workspace. If it does, the pipe has the app render its own frame to a PNG instead.
- **B. Background window messages** (PostMessage mouse and keyboard events to the window). No code change, but GPUI's hover and focus handling makes it unreliable.
- **C. A Hyper-V VM** with its own desktop and cursor. Fully isolated, but heavy, and GPU support inside the VM is fiddly.

**Done 2026-12-17:** the pipe is on `dev` behind `test-driver` (debug builds only), with a cloak so the test instance stays off the screen and out of the focus; PrintWindow works on it, so the in-app render fallback was not needed. The standing brief is `tools\lanes-next\tester-brief.md`.

The tester lane (Qwen, second slot) runs scripted and exploratory passes through option A on a scratch image, never a real library or device, and writes bug reports to `<Data>\bugs\`. The manager triages them into briefs. Several testers can run, one per Qwen slot, without touching your desktop.

## 8. Spec Kit

The official Spec Kit is a CLI (`uv tool install specify-cli --from git+https://github.com/github/spec-kit.git@<tag>`). `specify init --here --integration claude` writes the `/speckit-*` skills into the project's `.claude/skills` folder (v1.5.1 uses skills with hyphen names, not `.claude/commands`, and the old `--ai` flag is gone) and a `.specify/` folder with scripts, templates and a constitution. That is project-level, so both accounts and Qwen pick it up automatically. The third-party plugins (cc-spex, dev-gom) only wrap that CLI; I would use the official one. Decision: use it for new projects, and in Disk Atlas for **planning only**. A new plan (Y6 and later) goes through `/speckit-specify`, then `/speckit-clarify` (it asks you questions until the idea is unambiguous), then `/speckit-plan`. The output becomes the plan's design doc and lane list. Implementation stays on lanes, `lean-build` and the review gates, not on `/speckit-implement`.

**Done 2026-12-17:** `specify` v1.5.1 is installed with `uv tool install specify-cli --from git+https://github.com/github/spec-kit.git@v1.5.1`. `specify init` was checked in a scratch folder only and has not been run in the Disk Atlas repo. The note is in `.claude/docs/orchestration.md` ("Y6 planning starts in Spec Kit").

## 9. Other changes I would make

- **Trim the global plugin set.** `ecc` alone puts hundreds of skills into every lane's prompt. Turn it off globally, and enable it per project where you use it.
- **Drop the Astera skills** (`astera-*`) from the shared skills folder once the move to wmux is done.
- **One `start.ps1`:** `start.ps1 Y5` starts llama-server (in fast mode), the supervisor, the admin runner, the wmux workspace and its layout, the manager, and Watch. It is idempotent: run twice, it just focuses what is already running. `start.ps1 Y5 -Mode quiet` and `stop.ps1 Y5` do what their names say.
