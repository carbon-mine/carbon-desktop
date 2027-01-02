# SPDX-License-Identifier: MPL-2.0
"""Check launch input review, SupportPreview and SampleActivity renderer flows."""
import argparse
import json
import re
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import expect, sync_playwright

PROFILE = "0ddfed53-76d4-47f4-ab31-8cd392aa4a03"
OTHER = "3cbf08c1-c5d3-4456-89c5-0bf3db2bff9c"
RUN_ID = "8f6c53b0-9a14-4d6f-9c10-2e3b0f4a7c12"
MESSAGE = "Review found verified inputs for Minecraft 26.3 with managed Java 25."
STOP_FAILED = "Could not stop the protected sample. Try again, or close the sample window yourself."
EXIT_BLOCKED = (
    "Carbon Desktop stayed open because the protected sample's process tree was not confirmed empty. "
    "The protected sample ended without a confirmed outcome."
)
BRIDGE = """
([profileId, otherId, message]) => {
  const profile = {id: profileId, name: 'Launch review fixture', version: '26.3',
    memoryMiB: 2048, windowWidth: 1280, windowHeight: 720};
  const other = {...profile, id: otherId, name: 'Other review fixture'};
  const metadataSha1 = 'a'.repeat(40);
  const idleSession = () => ({
    sessionSupported: true,
    active: false,
    generation: 0,
    sequence: 0,
    profileId: null,
    runId: null,
    phase: null,
    outcome: null,
    closed: false,
    stopRequested: false,
    pendingSampleStop: false,
    exitAfterSample: false,
    exitBlocked: false,
    statusMessage: null,
    exitBlockedMessage: null,
    activeRuns: []
  });
  let nextCallbackId = 1;
  let nextListenerId = 1;
  const callbacks = new Map();
  const listeners = new Map();
  window.commands = [];
  window.sessionStatus = idleSession();
  window.supportPreviewQueue = [];
  window.pendingSupportPreviews = {};
  window.supportSaveQueue = [];
  window.pendingSupportSaves = {};
  window.sessionStatusQueue = [];
  window.pendingSessionStatuses = {};
  window.stopSessionQueue = [];
  window.pendingStops = {};
  window.makeSessionSnapshot = (overrides = {}) => ({...idleSession(), ...overrides});
  window.emitTauriEvent = (eventName, payload = null) => {
    const entries = listeners.get(eventName) ?? [];
    for (const entry of entries) {
      const cb = callbacks.get(entry.handler);
      if (cb) cb({event: eventName, id: entry.id, payload});
    }
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(eventName, eventId) {
      const entries = listeners.get(eventName);
      if (!entries) return;
      listeners.set(eventName, entries.filter(entry => entry.id !== eventId));
    }
  };
  function handleQueued(queue, pendingMap, fallback) {
    if (!queue.length) return fallback();
    const step = queue.shift();
    if (step.mode === 'resolve') return Promise.resolve(step.value);
    if (step.mode === 'reject') return Promise.reject(step.error);
    if (step.mode === 'defer') {
      return new Promise((resolve, reject) => {
        pendingMap[step.id] = {resolve, reject};
      });
    }
    throw new Error('Unknown queue step mode: ' + step.mode);
  }
  window.__TAURI_INTERNALS__ = {
    transformCallback(callback) {
      const id = nextCallbackId++;
      callbacks.set(id, callback);
      return id;
    },
    async invoke(command, args) {
      window.commands.push({command, args});
      if (command === 'plugin:event|listen') {
        const id = nextListenerId++;
        const entries = listeners.get(args.event) ?? [];
        entries.push({id, handler: args.handler});
        listeners.set(args.event, entries);
        return id;
      }
      if (command === 'plugin:event|unlisten') {
        window.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener(args.event, args.eventId);
        return null;
      }
      if (command === 'open_library') return {state:'ready'};
      if (command === 'is_comparison_review') return true;
      if (command === 'read_screenshot_summary') return {listed:0,incomplete:false,rows:[]};
      if (command === 'read_profile_icon') return null;
      if (command === 'read_server_binding') return {profileId:args.profileId,serverAddress:null,packSummary:null,readiness:'noServer',readinessMessage:'No saved address.'};
      if (command === 'read_instance_content') return {profileId:args.profileId,mods:{status:'ready',inventory:{instancePresent:true,rows:[{label:'Fixture mod',status:'Enabled'}],totalCount:1,notes:[]}},packs:{status:'ready',inventory:{gameRoot:'present',folders:[]}}};
      if (command === 'read_home_order')  return {pinned:[],recent:[]};
      if (command === 'set_instance_pin')  return {pinned:[],recent:[]};
      if (command === 'touch_recent_instance')  return {pinned:[],recent:[]};
      if (command === 'read_library_folders') return {revision:null,folders:[]};
      if (command === 'read_library_mode') return {mode:'instances', issue:null};
      if (command === 'personal_library') return [profile, other];
      if (command === 'inspect_vanilla_profile') {
        const installed = args.profileId === profileId && profile.version === '26.3';
        return {profileId: args.profileId, version: args.profileId === profileId ? profile.version : other.version,
          validation:{state:'cannotValidate',message:'Some checks could not be observed.',effective:null,
            issues:[{field:'javaVersion',severity:'unavailable',selected:'Unavailable',
              effective:'Java 25',reason:'No runtime observed.',remediation:'Check the Java selection.'}]},
          releaseType: 'release', javaMajor: 25, clientBytes: 1, assetIndexBytes: 1, libraryCount: 1,
          metadataSha1, origin: 'cache',
          runtime: {state: 'compatible', version: '25', source: 'Managed'},
          managedJava: {status: 'ready', major: 25}, clientFile: {status: installed ? 'verified' : 'missing'},
          gameFilesCached: installed, gameFilesPrepared: installed, sessionSupported: false, blockedReasons: []};
      }
      if (command === 'edit_profile_dialog') {
        if (window.changeVersion) profile.version = '1.21.1';
        else profile.memoryMiB += 512;
        return {profiles: [profile, other], selectedId: profileId};
      }
      if (command === 'prepare_game_files') {
        return new Promise(resolve => {
          window.completeFileVerification = () => resolve({profileId, version: profile.version,
            platform: 'windows-x86_64', metadataSha1, uniqueFiles: 1, totalBytes: 1, fetchedBytes: 0, reusedBytes: 1});
        });
      }
      if (command === 'review_installed_launch_inputs') {
        return new Promise(resolve => {
          window.completeReview = () => resolve({message});
        });
      }
      if (command === 'scan_game_store') {
        if (window.deferScan) return new Promise(resolve => {
          window.activeScan = {id: args.requestId, resolve};
        });
        return {state:'partial', generations:{scanned:3}, receipts:{truncated:true},
                objects:{presentUnverified:12,missing:2}};
      }
      if (command === 'cancel_store_scan') {
        if (args.requestId !== window.activeScan.id) throw Error('wrong scan');
        window.activeScan.resolve(null);
        return;
      }
      if (command === 'support_preview') {
        return handleQueued(window.supportPreviewQueue, window.pendingSupportPreviews, () => null);
      }
      if (command === 'save_support_bundle') {
        return handleQueued(window.supportSaveQueue, window.pendingSupportSaves, () => 'failed');
      }
      if (command === 'discard_support_preview') return;
      if (command === 'sandbox_session_status') {
        return handleQueued(window.sessionStatusQueue, window.pendingSessionStatuses, () => ({...window.sessionStatus}));
      }
      if (command === 'stop_sandbox_session') {
        return handleQueued(window.stopSessionQueue, window.pendingStops, () => ({
          status: 'unavailable',
          requested: 0,
          message: 'No active protected sample matches this instance.',
          snapshot: {...window.sessionStatus}
        }));
      }
      throw new Error('Unhandled in launch review test: ' + command);
    }
  };
}
"""


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def check_launch_review(page):
    play = page.get_by_role("button", name="Play", exact=True)
    play.click()
    expect(page.get_by_role("heading", name="Play requirements")).to_be_focused()
    assert all(entry["command"] != "review_installed_launch_inputs"
               for entry in page.evaluate("window.commands"))
    review = page.get_by_role("button", name="Review installed launch inputs", exact=True)
    review.click()
    expect(page.get_by_role("region", name="Current instance task")).to_be_focused()
    progress = "Verifying installed game files and managed Java…"
    expect(page.get_by_role("status").get_by_text(progress, exact=True)).to_be_visible()
    expect(page.get_by_role("complementary", name="Activity").get_by_text(progress, exact=True)).to_be_visible()
    expect(review).to_be_disabled()
    verify = page.get_by_role("button", name="Verify game files", exact=True)
    expect(verify).to_be_disabled()
    page.get_by_role("tab", name="Settings").click()
    validation = page.get_by_role("region", name="Settings validation")
    expect(validation).to_contain_text("Cannot validate")
    expect(validation).to_contain_text("Check the Java selection.")
    edit = page.get_by_role("button", name="Edit profile", exact=True)
    expect(edit).to_be_disabled()
    page.get_by_role("tab", name="Overview").click()
    commands = page.evaluate("window.commands")
    reviews = [entry["args"] for entry in commands
               if entry["command"] == "review_installed_launch_inputs"]
    assert reviews == [{"profileId": PROFILE}], reviews
    assert all(entry["command"] not in ["run_sandbox_session", "prepare_game_files", "edit_profile_dialog"]
               for entry in commands)
    page.evaluate("window.completeReview()")
    expect(page.get_by_text(MESSAGE, exact=True)).to_be_visible()
    review.click()
    page.locator(f"#instance-{OTHER}").click()
    play.click()
    expect(review).to_have_count(0)
    expect(page.get_by_text("A launch input review is in progress.", exact=True)).to_be_visible()
    expect(page.get_by_text("Prepare this instance to review its installed launch inputs.", exact=True)).to_be_visible()
    page.evaluate("window.completeReview()")
    expect(page.get_by_text("A launch input review is in progress.", exact=True)).to_have_count(0)
    result = page.get_by_text(MESSAGE, exact=True)
    expect(result).to_have_count(0)
    expect(page.get_by_text(re.compile("protected Minecraft launch", re.IGNORECASE))).to_be_visible()

    page.locator(f"#instance-{PROFILE}").click()
    for change in ["verify", "edit-settings", "edit-version"]:
        review.click()
        page.evaluate("window.completeReview()")
        expect(result).to_be_visible()
        if change == "verify":
            verify.click()
            expect(result).to_have_count(0)
            page.evaluate("window.completeFileVerification()")
            expect(review).to_be_enabled()
        else:
            page.evaluate(f"window.changeVersion = {str(change == 'edit-version').lower()}")
            page.get_by_role("tab", name="Settings").click()
            edit.click()
            play.click()
            expect(result).to_have_count(0)
            if change == "edit-version":
                expect(review).to_have_count(0)
            else:
                expect(review).to_be_enabled()


def check_support_preview(page):
    assert all(entry["command"] != "support_preview"
               for entry in page.evaluate("window.commands"))
    page.get_by_text("Advanced setup and diagnostics", exact=True).click()
    trigger = page.get_by_role("button", name="Support bundle preview", exact=True)
    expect(trigger).to_be_visible()

    # A populated preview is required. The renderer passes only its opaque review ID.
    page.evaluate("window.supportPreviewQueue.push({mode: 'defer', id: 'preview-1'})")
    trigger.click()
    dialog = page.get_by_role("dialog", name="Support bundle preview")
    expect(dialog).to_be_visible()
    expect(dialog.get_by_text("Nothing is sent.")).to_be_visible()
    save = dialog.get_by_role("button", name="Save support ZIP…", exact=True)
    expect(save).to_have_count(0)
    expect(dialog.get_by_role("status")).to_have_text("Preparing preview…")
    page.evaluate(
        "window.pendingSupportPreviews['preview-1'].resolve("
        "{reviewId: 'review-1', eventCount: 2, totalBytes: 128, text: 'synthetic-event-1\\nsynthetic-event-2'})"
    )
    expect(dialog.get_by_text("2 events · 128 bytes", exact=True)).to_be_visible()
    expect(dialog.locator("pre")).to_have_text("synthetic-event-1\nsynthetic-event-2")
    expect(dialog.get_by_role("status")).to_have_count(0)
    assert not page.evaluate("window.commands.some(entry => entry.command === 'save_support_bundle')")
    page.evaluate(
        "window.supportSaveQueue.push({mode:'defer', id:'picker'}, {mode:'resolve', value:'exists'}, "
        "{mode:'reject', error:'/private/destination.zip'}, {mode:'resolve', value:'saved'}, "
        "{mode:'resolve', value:'syncFailed'}, {mode:'resolve', value:'stale'})"
    )
    save.click()
    expect(save).to_be_disabled()
    expect(dialog.get_by_role("button", name="Close", exact=True)).to_be_disabled()
    page.keyboard.press("Escape")
    expect(dialog).to_be_visible()
    page.evaluate("window.pendingSupportSaves.picker.resolve('cancelled')")
    expect(dialog.get_by_role("status")).to_have_text("Save cancelled.")
    save.click()
    expect(dialog.get_by_role("alert")).to_contain_text("Choose a new filename.")
    save.click()
    expect(dialog.get_by_role("alert")).to_contain_text("Could not complete the save.")
    expect(dialog).not_to_contain_text("private")
    save.click()
    expect(dialog.get_by_role("status")).to_have_text("Support ZIP saved.")
    save.click()
    expect(dialog.get_by_role("alert")).to_contain_text("The ZIP was written")
    save.click()
    expect(dialog.get_by_role("alert")).to_contain_text("Diagnostics changed.")
    expect(save).to_be_disabled()
    dialog.get_by_role("button", name="Close", exact=True).click()
    expect(dialog).to_have_count(0)

    # Empty preview (Ok(None) -> null).
    page.evaluate("window.supportPreviewQueue.push({mode: 'resolve', value: null})")
    trigger.click()
    expect(dialog).to_be_visible()
    expect(dialog.get_by_text("No diagnostic events to show.", exact=True)).to_be_visible()
    expect(dialog.locator("pre")).to_have_count(0)
    expect(save).to_have_count(0)
    expect(dialog.get_by_role("alert")).to_have_count(0)
    dialog.get_by_role("button", name="Close", exact=True).click()
    expect(dialog).to_have_count(0)

    # Failed preview (Err(String)).
    page.evaluate("window.supportPreviewQueue.push({mode: 'reject', error: 'Carbon could not prepare a redacted preview.'})")
    trigger.click()
    expect(dialog).to_be_visible()
    expect(dialog.get_by_role("alert")).to_have_text("Carbon could not prepare the preview.")
    expect(save).to_have_count(0)
    dialog.get_by_role("button", name="Close", exact=True).click()
    expect(dialog).to_have_count(0)

    # Stale preview response ignored after closing and reopening.
    page.evaluate(
        "window.supportPreviewQueue.push("
        "{mode: 'defer', id: 'stale-preview'}, "
        "{mode: 'resolve', value: {reviewId: 'fresh', eventCount: 1, totalBytes: 64, text: 'fresh-synthetic-preview'}})"
    )
    trigger.click()
    expect(dialog.get_by_role("status")).to_have_text("Preparing preview…")
    dialog.get_by_role("button", name="Close", exact=True).click()
    expect(dialog).to_have_count(0)
    trigger.click()
    expect(dialog.get_by_text("1 events · 64 bytes", exact=True)).to_be_visible()
    expect(dialog.locator("pre")).to_have_text("fresh-synthetic-preview")
    page.evaluate(
        "window.pendingSupportPreviews['stale-preview'].resolve("
        "{reviewId: 'stale', eventCount: 9, totalBytes: 999, text: 'stale-synthetic-preview'})"
    )
    expect(dialog.locator("pre")).to_have_text("fresh-synthetic-preview")
    expect(dialog.get_by_text("stale-synthetic-preview", exact=True)).to_have_count(0)
    dialog.get_by_role("button", name="Close", exact=True).click()
    expect(dialog).to_have_count(0)

    page.get_by_role("button", name="Scan game storage").click()
    storage = page.get_by_role("dialog", name="Game file storage")
    expect(storage.get_by_role("status")).to_have_text("Partial results")
    expect(storage.get_by_text("12", exact=True)).to_be_visible()
    page.evaluate("window.deferScan=true")
    storage.get_by_role("button", name="Scan again").click()
    storage.get_by_role("button", name="Cancel scan").click()
    expect(storage.get_by_role("status")).to_have_text("Scan cancelled.")
    storage.get_by_role("button", name="Close", exact=True).click()
    expect(storage).to_have_count(0)

    support_calls = [entry for entry in page.evaluate("window.commands")
                     if entry["command"] == "support_preview"]
    assert len(support_calls) == 5, support_calls
    assert all(entry.get("args") in (None, {}) for entry in support_calls), support_calls
    commands = page.evaluate("window.commands")
    saves = [entry["args"] for entry in commands if entry["command"] == "save_support_bundle"]
    assert saves == [{"reviewId": "review-1"}] * 6, saves
    discarded = [entry["args"] for entry in commands if entry["command"] == "discard_support_preview"]
    assert discarded == [{"reviewId": key} for key in ("review-1", "stale", "fresh")], discarded


def check_sample_activity(page):
    activity = page.get_by_role("complementary", name="Activity")
    commands = page.evaluate("window.commands")
    assert any(entry["command"] == "plugin:event|listen" and entry["args"].get("event") == "session-run-update"
               for entry in commands), commands
    initial_status_calls = [entry for entry in commands if entry["command"] == "sandbox_session_status"]
    assert len(initial_status_calls) >= 1, initial_status_calls
    assert all(entry.get("args") in (None, {}) for entry in initial_status_calls), initial_status_calls

    stop_button = activity.get_by_role("button", name="Stop sample", exact=True)
    stopping_button = activity.get_by_role("button", name="Stopping…", exact=True)
    expect(stop_button).to_have_count(0)
    expect(activity.get_by_role("alert")).to_have_count(0)

    # Event payload is treated as a notification only; UI refreshes from sandbox_session_status.
    page.evaluate(
        """([profileId, runId]) => {
          window.sessionStatus = window.makeSessionSnapshot({
            active: true,
            generation: 1,
            sequence: 1,
            profileId,
            runId,
            phase: 'running',
            statusMessage: null,
            activeRuns: [{run: runId, instance: profileId, phase: 'running'}]
          });
          window.emitTauriEvent('session-run-update', {active: false, profileId: null});
        }""",
        [PROFILE, RUN_ID],
    )
    expect(activity.get_by_role("status").get_by_text("Protected sample running", exact=True)).to_be_visible()
    expect(stop_button).to_be_visible()
    expect(stop_button).to_be_enabled()

    # Running status message + Stop sample -> pending -> requested (disabled).
    page.evaluate(
        """([profileId, runId]) => {
          window.sessionStatus = window.makeSessionSnapshot({
            active: true,
            generation: 1,
            sequence: 2,
            profileId,
            runId,
            phase: 'running',
            statusMessage: 'The protected sample is running in its isolated window.',
            activeRuns: [{run: runId, instance: profileId, phase: 'running'}]
          });
          window.stopSessionQueue.push({mode: 'defer', id: 'stop-1'});
          window.emitTauriEvent('session-run-update', window.sessionStatus);
        }""",
        [PROFILE, RUN_ID],
    )
    expect(activity.get_by_role("status").get_by_text(
        "The protected sample is running in its isolated window.", exact=True
    )).to_be_visible()
    stop_button.click()
    expect(stopping_button).to_be_visible()
    expect(stopping_button).to_be_disabled()
    page.evaluate(
        """([profileId, runId]) => {
          const next = window.makeSessionSnapshot({
            active: true,
            generation: 1,
            sequence: 3,
            profileId,
            runId,
            phase: 'stopping',
            stopRequested: true,
            statusMessage: 'Stopping the protected sample…',
            activeRuns: [{run: runId, instance: profileId, phase: 'stopping'}]
          });
          window.sessionStatus = next;
          window.pendingStops['stop-1'].resolve({
            status: 'requested',
            requested: 1,
            message: 'Stopping the protected sample…',
            snapshot: next
          });
        }""",
        [PROFILE, RUN_ID],
    )
    expect(activity.get_by_role("status").get_by_text("Stopping the protected sample…", exact=True)).to_be_visible()
    expect(stopping_button).to_be_visible()
    expect(stopping_button).to_be_disabled()

    # pendingSampleStop keeps Stop sample disabled before run admission.
    page.evaluate(
        """(profileId) => {
          window.sessionStatus = window.makeSessionSnapshot({
            active: true,
            generation: 2,
            sequence: 4,
            profileId,
            pendingSampleStop: true,
            exitAfterSample: true,
            statusMessage: 'Starting the protected sample in its isolated window…'
          });
          window.emitTauriEvent('session-run-update', window.sessionStatus);
        }""",
        PROFILE,
    )
    expect(activity.get_by_role("status").get_by_text(
        "Starting the protected sample in its isolated window…", exact=True
    )).to_be_visible()
    expect(stopping_button).to_be_visible()
    expect(stopping_button).to_be_disabled()

    # stop_sandbox_session status === 'failed' surfaces backend error and permits retry.
    page.evaluate(
        """([profileId, runId, stopFailed]) => {
          const current = window.makeSessionSnapshot({
            active: true,
            generation: 2,
            sequence: 5,
            profileId,
            runId,
            phase: 'running',
            statusMessage: 'The protected sample is running in its isolated window.',
            activeRuns: [{run: runId, instance: profileId, phase: 'running'}]
          });
          window.sessionStatus = current;
          window.stopSessionQueue.push({
            mode: 'resolve',
            value: {status: 'failed', requested: 0, message: stopFailed, snapshot: current}
          });
          window.emitTauriEvent('session-run-update', current);
        }""",
        [PROFILE, RUN_ID, STOP_FAILED],
    )
    expect(stop_button).to_be_enabled()
    stop_button.click()
    expect(activity.get_by_role("alert").get_by_text(STOP_FAILED, exact=True)).to_be_visible()
    expect(stop_button).to_be_enabled()

    # Rejected stop_sandbox_session surfaces fallback error message.
    page.evaluate("window.stopSessionQueue.push({mode: 'reject', error: 'Synthetic IPC error'})")
    stop_button.click()
    expect(activity.get_by_role("alert").get_by_text(
        "Could not stop the sample. Retry or close its window.", exact=True
    )).to_be_visible()
    expect(stop_button).to_be_enabled()

    # Stale sandbox_session_status response cannot re-enable stop after drain.
    page.evaluate(
        """([profileId, runId]) => {
          const drained = window.makeSessionSnapshot({
            active: false,
            generation: 2,
            sequence: 6,
            profileId,
            runId,
            phase: 'finished',
            outcome: {run: runId, instance: profileId, end: 'completed', drained: true, resourceLimit: null},
            closed: true,
            stopRequested: true,
            statusMessage: 'The protected sample completed.'
          });
          window.sessionStatus = drained;
          window.sessionStatusQueue.push(
            {mode: 'defer', id: 'stale-active'},
            {mode: 'resolve', value: drained}
          );
          window.emitTauriEvent('session-run-update', null);
          window.emitTauriEvent('session-run-update', null);
        }""",
        [PROFILE, RUN_ID],
    )
    expect(stop_button).to_have_count(0)
    expect(stopping_button).to_have_count(0)
    page.evaluate(
        """([profileId, runId]) => {
          window.pendingSessionStatuses['stale-active'].resolve(window.makeSessionSnapshot({
            active: true,
            generation: 2,
            sequence: 5,
            profileId,
            runId,
            phase: 'running',
            statusMessage: 'Stale running snapshot'
          }));
        }""",
        [PROFILE, RUN_ID],
    )
    expect(stop_button).to_have_count(0)
    expect(stopping_button).to_have_count(0)
    expect(activity.get_by_text("Stale running snapshot", exact=True)).to_have_count(0)

    # Exit-blocked alert renders even while inactive, then clears when idle.
    page.evaluate(
        """([profileId, runId, exitBlocked]) => {
          window.sessionStatus = window.makeSessionSnapshot({
            active: false,
            generation: 2,
            sequence: 7,
            profileId,
            runId,
            closed: true,
            exitBlocked: true,
            exitBlockedMessage: exitBlocked
          });
          window.emitTauriEvent('session-run-update', window.sessionStatus);
        }""",
        [PROFILE, RUN_ID, EXIT_BLOCKED],
    )
    expect(activity.get_by_role("alert").get_by_text(EXIT_BLOCKED, exact=True)).to_be_visible()
    expect(stop_button).to_have_count(0)

    page.evaluate(
        """() => {
          window.sessionStatus = window.makeSessionSnapshot();
          window.emitTauriEvent('session-run-update', window.sessionStatus);
        }"""
    )
    expect(activity.get_by_role("alert")).to_have_count(0)

    final_commands = page.evaluate("window.commands")
    stop_calls = [entry["args"] for entry in final_commands if entry["command"] == "stop_sandbox_session"]
    assert stop_calls == [{"profileId": PROFILE}] * 3, stop_calls
    status_calls = [entry for entry in final_commands if entry["command"] == "sandbox_session_status"]
    assert all(entry.get("args") in (None, {}) for entry in status_calls), status_calls
    assert all(entry["command"] != "run_sandbox_session" for entry in final_commands)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", help="Installed Chromium channel, for example msedge")
    args = parser.parse_args()
    dist = Path(__file__).resolve().parents[1] / "dist"
    if not (dist / "index.html").is_file():
        parser.error("run bun run build first")
    with ThreadingHTTPServer(("127.0.0.1", 0), partial(QuietHandler, directory=dist)) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(channel=args.channel)
                page = browser.new_page(viewport={"width": 1040, "height": 760})
                errors = []
                page.on("pageerror", lambda exc: errors.append(str(exc)))
                page.add_init_script(f"({BRIDGE})({json.dumps([PROFILE, OTHER, MESSAGE])})")
                page.goto(f"http://127.0.0.1:{server.server_port}/")
                check_launch_review(page)
                check_support_preview(page)
                check_sample_activity(page)
                assert not errors, errors
                browser.close()
        finally:
            server.shutdown()
    print("Launch input, SupportPreview and SampleActivity renderer bridge checks passed")


if __name__ == "__main__":
    main()
