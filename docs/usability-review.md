# Usability review script

This document is the repeatable first-play script for CDESK-69. It exists so a
reviewer can run the same five scenarios at a fixed build without chat history
and record one comparable outcome per scenario. It is a script, not a result:
no native run has been recorded against this branch, so every result row below
is **Pending**.

The historical 26 November walkthrough and the owner's wording are in
[Owner review](owner-review.md). This script replaces the informal candidate
walkthrough as the repeatable artifact and does not rewrite that history.

## Evidence boundary

- A run is native only when it happened on physical hardware for the named
  target. WSL, virtual displays and CI smokes are labelled separately and never
  satisfy a native row.
- A **Pass** means the scenario's steps and expected observations matched. It
  does not qualify gameplay, an entitled account, distribution or release.
- Do not claim a world entry unless the reviewer saw the game window load the
  named disposable world and then reopen it. A selected target, a Java start, a
  Play press or a failed join is not a world entry.
- Use a disposable fixture root and synthetic fixtures. Do not use personal
  profiles, saves, accounts, credentials or a real game installation as input.
  Keep evidence outside Git and redact tokens, codes, names, UUIDs and personal
  paths.
- If a step cannot run because the environment lacks network, an entitled
  session, a qualified runtime or hardware, record **Blocked** with the exact
  stopping point instead of inferring the result.

## Recording a run

Copy this table for each run and fill every field. Use the same field names in
the Jira comment or evidence note.

| Field | Value |
| --- | --- |
| Tested SHA | Pending |
| Branch or build label | Pending |
| Executable SHA-256 | Pending |
| OS and architecture | Pending |
| Session | Pending — native Windows x64, native Linux x64, WSL, or virtual display |
| Display scale and theme | Pending |
| Data root | Pending — absolute disposable fixture root |
| Fixture set | Pending — `empty`, `default`, `faults`, `large`, or a reused root |
| Account class | Pending — unconfigured, developer simulation, configured signed out, or configured entitled |
| Input path | Pending — mouse, keyboard, UI Automation, or AT-SPI |
| Started and finished (UTC) | Pending |
| Evidence links | Pending — outside Git |

Result values:

| Result | Meaning |
| --- | --- |
| **Pending** | No run has been recorded at this SHA. This is the only value in this document today. |
| **Pass** | Every step and expected observation matched. A terminal blocker was explained and actionable; no unobserved capability was claimed. |
| **Fail** | A state, action or message differed from the expected observation, or data changed unexpectedly. |
| **Blocked** | The environment prevented a step. The record names the last completed step and what remains unverified. |

## Before each run

1. Build or obtain the locked GPUI launcher and record the executable SHA-256.
   Build instructions and prerequisites are in the [build runbook](implementation.md)
   and [GPUI guide](gpui.md).
2. Seed a fresh disposable root with an absolute path. The commands are from
   [Development preview fixtures](dev-fixtures.md):

   ```powershell
   # Empty first-use root for scenario 1.
   .\target\debug\carbon-desktop-gpui.exe --seed-fixtures empty --fixture-root <absolute-root>

   # Varied default root for scenarios 2-4.
   .\target\debug\carbon-desktop-gpui.exe --seed-fixtures default --fixture-root <absolute-root>

   # Repair root for scenario 5B.
   .\target\debug\carbon-desktop-gpui.exe --seed-fixtures faults --fixture-root <absolute-root>
   ```

3. Reopen a seeded root with `--fixture-root <absolute-root>` and no seed flag.
   Do not reseed between restart checks.
4. Record whether the build is unconfigured or configured for Microsoft sign-in,
   and whether an entitled account is available. A credential-free run may use
   the developer simulation described in
   [Developer account simulation](dev-account-simulation.md), but the record must
   label it as synthetic.

## Scenario summary

| # | Scenario | Required environment | Result |
| --- | --- | --- | --- |
| 1 | First run and account gate | Native desktop; empty disposable root; unconfigured or simulated account | **Pending** |
| 2 | Vanilla profile through setup | Native desktop; disposable root; optional network for metadata and game files | **Pending** |
| 3 | Protected play and world entry | Native desktop; setup/account blockers plus, for the final step, a qualified runtime and disposable world | **Pending** |
| 4 | Restart and reopen | Native desktop; one seeded root reused across two launches | **Pending** |
| 5 | Interrupted prepare and repair | Native desktop; `default` and `faults` roots; optional network or cache for the real prepare part | **Pending** |

## Scenario 1 — First run and account gate

Purpose: a new player can tell what to do on an empty launcher and what the
account state means, without looking for an account action that does not exist.

Run record:

| Field | Value |
| --- | --- |
| Tested SHA | Pending |
| OS and architecture | Pending |
| Data root | Pending |
| Account class | Pending |
| Result | **Pending** |
| Observed result | Not run |
| Evidence links | Pending |

Steps:

1. Launch the empty root from a cold start. Record time to an interactive
   window and whether any dialog opens unasked.
2. Inspect Home and Library. Confirm the library is empty, the guidance names a
   next action, and no error or corrupt-library notice appears.
3. Open the account control in the toolbar. In an unconfigured build it reads
   **Minecraft account** and explains that sign-in is not configured in this
   build; there is no sign-in or launcher action. In a configured build, record
   the body action (**Sign in with Microsoft** or **Add Microsoft account**) and
   the saved-account list. In a simulated build, record the **Test account**
   label and the synthetic panel.
4. Close the account dialog with Escape and confirm focus returns to the
   toolbar control.
5. State in one sentence what the launcher wants the player to do next.

Expected observation: the empty state and the account state are honest and
consistent. An unconfigured build offers no dead sign-in action; a simulated
build never presents synthetic state as entitlement.

Stop condition: stop after the account dialog closes. Profile creation belongs
to scenario 2.

| Observed result | Evidence |
| --- | --- |
| Pending | Pending |

## Scenario 2 — Vanilla profile through setup

Purpose: a player can create or select a vanilla profile, reach setup, and see
the next action and why Play is unavailable.

Run record:

| Field | Value |
| --- | --- |
| Tested SHA | Pending |
| OS and architecture | Pending |
| Data root | Pending |
| Account class | Pending |
| Result | **Pending** |
| Observed result | Not run |
| Evidence links | Pending |

Steps:

1. From the empty root, press Ctrl+N or use the create action. Record the form
   title, the default name, the version choice, and the focus position.
2. Choose Minecraft 26.3 (or the version named by the form), save, and confirm
   the new instance appears once in Library and is selected.
3. On Overview, record the Play label and its status line. A new instance is
   expected to read **Setup required** or **Java required** rather than a ready
   state.
4. In the setup diagnostics area of Overview, choose **Check setup**. Record the
   validation state, metadata result, Java result, client state and any
   disclosure rows. If the form offers **Recheck setup** after a result, use it
   and compare the two reports.
5. Follow the next available action — **Prepare managed JDK**, **Choose Java
   folder**, or **Import client JAR**. If metadata or downloads are unavailable,
   record **Blocked** at that step with the exact message.
6. Return to Overview and read the next action and Play status again. Confirm
   the app does not claim the instance is installed or playable when a step
   remains.

Expected observation: the form is keyboard-operable, the saved profile is not
duplicated, the setup report distinguishes verified, missing and unavailable
inputs, and the next action is visible without opening a log.

Stop condition: stop before Play and world entry. This scenario qualifies setup
comprehension, not gameplay.

| Observed result | Evidence |
| --- | --- |
| Pending | Pending |

## Scenario 3 — Protected play and world entry

Purpose: Play explains the exact blocker instead of silently failing, and any
world-entry claim is backed by an observed entry.

Run record:

| Field | Value |
| --- | --- |
| Tested SHA | Pending |
| OS and architecture | Pending |
| Data root | Pending |
| Account class | Pending — name whether the final entry step had an entitled account |
| Result | **Pending** |
| Observed result | Not run |
| Evidence links | Pending |

Steps:

1. Reopen the `default` fixture root. In Worlds mode select a projected world,
   for example one from **Targets · mixed** or an **Alex** instance. Record the
   **Backing instance** label and the statement that this screen does not launch
   a world.
2. Switch to Instances mode and select the same backing instance. In a
   substituted build, repeat with a profile the reviewer created in scenario 2.
3. Read the Play status. Record the exact string: **Setup required**, **Java
   required**, **Sign-in unavailable**, **Account required**, **Account check
   required**, **Launch unavailable**, **Pack requirements**, **Join
   unavailable**, or the server-bound **Review join** label.
4. Press **Play** (or **Review join** for a bound instance). Confirm the app
   opens Overview and focuses the next-action region instead of starting an
   unexplained process.
5. Where setup, account and runtime are available, repeat until the app reaches
   its honest terminal blocker and record the last actionable step. Where a
   qualified runtime, protected launch and entitled session are available and a
   disposable world exists, continue to world entry.
6. If world entry occurred, record the world name, the observed game window,
   time to load, the exit path, and a reopen of the same world. If it did not
   occur, write **No world entry observed** and do not mark the gameplay part
   Pass.

Expected observation: every Play press has a visible reason and a next action;
no game process starts without the named prerequisites; a world entry is only
recorded from an observed loaded world.

Stop condition: the environment's real account/play boundary. A run that stops
there is still useful when it records the exact boundary.

| Observed result | Evidence |
| --- | --- |
| Pending | Pending |

## Scenario 4 — Restart and reopen

Purpose: presentation choices survive a clean restart without changing profile,
target, setting or save data.

Run record:

| Field | Value |
| --- | --- |
| Tested SHA | Pending |
| OS and architecture | Pending |
| Data root | Pending |
| Account class | Pending |
| Result | **Pending** |
| Observed result | Not run |
| Evidence links | Pending |

Steps:

1. From the seeded `default` root, move the main window to a known position and
   record the coordinates and size. Do not maximize or resize it; the launcher
   restores a saved windowed position, and older saved dimensions and maximized
   state are ignored.
2. Change the appearance to the non-default theme and switch the library
   presentation in App settings between **Worlds** and **Instances**.
3. Select an instance and record its name, the visible tab and the status line.
   Record a listing or digest of the profile/save files before exit if the run
   needs data-preservation evidence.
4. Close with Ctrl+W or the native close control and confirm the process exits
   without a crash dialog.
5. Relaunch with the same `--fixture-root` and no seed flag. Do not reset the
   root.
6. Verify the saved windowed position, the selected appearance and the library
   presentation. Verify the same instance and library contents are present and
   that no duplicate profile, missing save, changed setting or setup regression
   appeared. Record which instance is selected on launch; the launcher selects
   the first library profile, not necessarily the pre-exit selection.
7. Compare the before/after listing or digest if one was taken.

Expected observation: appearance, windowed placement and library mode persist;
profile, target, setting and save data are unchanged; the setup state is not
silently upgraded by the restart.

Stop condition: stop after the relaunched window is inspected. Do not launch a
game in this scenario.

| Observed result | Evidence |
| --- | --- |
| Pending | Pending |

## Scenario 5 — Interrupted prepare and repair

Purpose: interrupted work is visible, resumable and never presented as
installed; a missing shared object is repairable without losing player data.

Run record:

| Field | Value |
| --- | --- |
| Tested SHA | Pending |
| OS and architecture | Pending |
| Data root | Pending — record both the `default` and `faults` roots if both are used |
| Account class | Pending |
| Result | **Pending** |
| Observed result | Not run |
| Evidence links | Pending |

Part A — interrupted fixture update (deterministic, offline):

1. Open the `default` root and choose **Review tools**. Find the **Forest
   sample** row in the interrupted state. Record its status, active generation
   and the **Resume update** action.
2. Choose **Resume update** and observe progress, cancellation availability and
   the terminal state. Confirm the row does not claim the update is active
   before staging completes.
3. Choose **Activate B** when offered. Confirm the independent sample save and
   settings survive and a rollback remains available.
4. On a healthy row, choose **Simulate interruption**, then **Cancel update** or
   **Resume update** as offered. Confirm the row returns to a consistent state
   and no partial generation is reported as active.

Part B — missing shared object repair (deterministic, offline):

1. Close the `default` root and open the `faults` root from the same executable.
2. Confirm Review tools reports the missing shared object and the primary action
   is **Repair files**.
3. Run **Repair files** and record every dependent instance that becomes
   healthy. Confirm the repair is shared rather than scoped to one row and that
   no save or setting changed.

Part C — real managed prepare (optional, network or verified cache):

1. On a personal instance with a reviewed metadata plan and Java, choose
   **Prepare this instance**, cancel during transfer, and record the exact
   progress and cancellation message.
2. Close and reopen the root. Confirm the instance is not reported installed and
   the action is still prepare or retry, not Play.
3. Choose **Prepare this instance** or **Retry installation** and record whether
   already verified objects were reused and whether any partial file was
   accepted. If metadata, network or cache is unavailable, record **Blocked** for
   this part.

Expected observation: interrupted staging is never reported as installed; resume
and repair are explicit; repair restores all dependants; existing saves and
settings are preserved; cancellation does not corrupt the last active state.

Stop condition: a real world entry is out of scope for this scenario. Part C may
be recorded as **Blocked** while Parts A and B pass.

| Observed result | Evidence |
| --- | --- |
| Pending | Pending |

## Repeating and reporting

- Run on native Windows x64 first, then native Linux x64 when hardware is
  available. Do not merge WSL or virtual-display evidence into a native row.
- Re-run the affected scenarios when a pull request changes a shared account,
  install, storage or supervision path, and link the run to the corresponding
  CDESK-74 regression mapping.
- Record the completed run in a CDESK-69 Jira comment with the tested SHA, data
  root, account class, result per scenario and evidence location. Keep raw
  evidence outside Git.
- A **Fail** opens a follow-up ticket with the exact step, expected and observed
  state. A **Blocked** row leaves the unverified claim open and must not be
  described as passing.

Related procedures: [Owner review](owner-review.md),
[Development preview fixtures](dev-fixtures.md),
[Developer account simulation](dev-account-simulation.md),
[Accounts and entitlements](account.md),
[Play authorization](play-authorization.md),
[Installation repair](storage-repair.md) and
[Build, run and review](implementation.md).
