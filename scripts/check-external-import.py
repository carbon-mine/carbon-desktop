"""Exercise ExternalImport.svelte with synthetic previews, opt-ins, errors and no network."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
import json
import re

from playwright.sync_api import expect, sync_playwright

PROFILE_ID = "0ddfed53-76d4-47f4-ab31-8cd392aa4a03"
SESSION_REFUSED = "11111111-1111-4111-8111-111111111111"
SESSION_STALE = "22222222-2222-4222-9222-222222222222"
SESSION_SUCCESS = "33333333-3333-4333-a333-333333333333"
SESSION_RELOAD_BACKEND = "44444444-4444-4444-b444-444444444444"
SESSION_RELOAD_FRONTEND = "55555555-5555-4555-8555-555555555555"

IMPORTED_PROFILE_1 = "66666666-6666-4666-9666-666666666666"
IMPORTED_PROFILE_2 = "77777777-7777-4777-a777-777777777777"
IMPORTED_PROFILE_3 = "88888888-8888-4888-b888-888888888888"

SCOPE_TEXT = (
    "Preview only. The source instance is read and copied, never changed. "
    "Choose Import instance to create a separate Carbon instance."
)
BLOCKED_TEXT = (
    "Import is unavailable until the refused rows are resolved. "
    "Cancel keeps the source unchanged."
)
STALE_PLAN_REVISION = (
    "The import preview changed. Review the updated plan before importing."
)
IMPORTED_MESSAGE = "Instance imported. Review the instance's remaining requirements."
RELOAD_REQUIRED_MESSAGE = "Instance imported. Reload the library to resume editing."
BACKEND_REFRESH_ERROR = "Could not read the updated profile index."
FRONTEND_REFRESH_ERROR = "The profile directory could not be read."


def build_bridge_script() -> str:
    config = {
        "profileId": PROFILE_ID,
        "sessions": {
            "refused": SESSION_REFUSED,
            "stale": SESSION_STALE,
            "success": SESSION_SUCCESS,
            "reloadBackend": SESSION_RELOAD_BACKEND,
            "reloadFrontend": SESSION_RELOAD_FRONTEND,
        },
        "importedProfiles": {
            "success": IMPORTED_PROFILE_1,
            "reloadBackend": IMPORTED_PROFILE_2,
            "reloadFrontend": IMPORTED_PROFILE_3,
        },
        "scopeText": SCOPE_TEXT,
        "blockedText": BLOCKED_TEXT,
        "stalePlanRevision": STALE_PLAN_REVISION,
        "importedMessage": IMPORTED_MESSAGE,
        "reloadRequiredMessage": RELOAD_REQUIRED_MESSAGE,
        "backendRefreshError": BACKEND_REFRESH_ERROR,
        "frontendRefreshError": FRONTEND_REFRESH_ERROR,
    }
    return f"""
(() => {{
  const cfg = {json.dumps(config)};
  const baseId = cfg.profileId;

  let profiles = [
    {{
      id: baseId,
      name: 'Test instance',
      version: '1.21.1',
      memoryMiB: 2048,
      windowWidth: 1280,
      windowHeight: 720
    }}
  ];

  let worlds = [
    {{
      key: baseId + ':sample',
      id: {{ instance: baseId, directory: 'sample' }},
      displayName: 'Sample world',
      backing: 'local',
      instanceName: 'Test instance',
      version: '1.21.1',
      loader: null,
      selected: true,
      issue: null,
      launch: 'unavailable'
    }}
  ];

  let previewQueue = [];
  let activeSession = null;
  let pendingPickerResolve = null;
  let holdNextConfirm = false;
  let pendingConfirmResolve = null;
  let failNextPersonalReadError = null;

  function clone(value) {{
    return JSON.parse(JSON.stringify(value));
  }}

  function buildPublishableDto(session) {{
    const selectedWorlds = session.worlds.filter((w) => w.selected).map((w) => w.label);
    const rows = [
      {{
        id: 'migration-row-0',
        label: 'Instance name',
        decision: 'mapped',
        decisionLabel: 'Mapped',
        value: session.displayName,
        reason: 'Mapped exactly.',
        accessibility: `Instance name: ${{session.displayName}}. Mapped exactly.`
      }},
      {{
        id: 'migration-row-1',
        label: 'Minecraft version',
        decision: 'mapped',
        decisionLabel: 'Mapped',
        value: session.version,
        reason: 'Mapped exactly.',
        accessibility: `Minecraft version: ${{session.version}}. Mapped exactly.`
      }}
    ];

    if (session.worlds.length > 0) {{
      const worldsMapped = selectedWorlds.length > 0;
      const worldValue = worldsMapped ? selectedWorlds.join(', ') : 'Not imported';
      const worldReason = worldsMapped
        ? 'Mapped exactly.'
        : 'Not imported; opt in to include it.';
      rows.push({{
        id: 'migration-row-2',
        label: 'Worlds',
        decision: worldsMapped ? 'mapped' : 'omitted',
        decisionLabel: worldsMapped ? 'Mapped' : 'Omitted',
        value: worldValue,
        reason: worldReason,
        accessibility: `Worlds: ${{worldValue}}. ${{worldReason}}`
      }});
    }}

    if (session.screenshotsCount > 0) {{
      const shotsMapped = session.includeScreenshots;
      const unit = session.screenshotsCount === 1 ? 'file' : 'files';
      const shotsValue = `${{session.screenshotsCount}} ${{unit}}`;
      const shotsReason = shotsMapped
        ? 'Mapped exactly.'
        : 'Not imported; opt in to include it.';
      rows.push({{
        id: 'migration-row-3',
        label: 'Screenshots',
        decision: shotsMapped ? 'mapped' : 'omitted',
        decisionLabel: shotsMapped ? 'Mapped' : 'Omitted',
        value: shotsValue,
        reason: shotsReason,
        accessibility: `Screenshots: ${{shotsValue}}. ${{shotsReason}}`
      }});
    }}

    if (session.serverAddress !== null) {{
      const serverMapped = session.includeServerAddress;
      const serverValue = session.serverAddress;
      const serverReason = serverMapped
        ? 'Mapped exactly.'
        : 'Not imported; opt in to include it.';
      rows.push({{
        id: 'migration-row-4',
        label: 'Server address',
        decision: serverMapped ? 'mapped' : 'omitted',
        decisionLabel: serverMapped ? 'Mapped' : 'Omitted',
        value: serverValue,
        reason: serverReason,
        accessibility: `Server address: ${{serverValue}}. ${{serverReason}}`
      }});
    }}

    const mapped = rows.filter((r) => r.decision === 'mapped').length;
    const omitted = rows.filter((r) => r.decision === 'omitted').length;
    const refused = rows.filter((r) => r.decision === 'refused').length;

    return {{
      sessionId: session.sessionId,
      planRevision: session.planRevision,
      displayName: session.displayName,
      shapeLabel: session.shapeLabel,
      version: session.version,
      summary: `${{mapped}} mapped · ${{omitted}} omitted · ${{refused}} refused`,
      mapped,
      omitted,
      refused,
      publishable: refused === 0,
      scopeText: cfg.scopeText,
      blockedText: refused === 0 ? null : cfg.blockedText,
      worlds: clone(session.worlds),
      screenshotsCount: session.screenshotsCount,
      includeScreenshots: session.includeScreenshots,
      serverAddress: session.serverAddress,
      includeServerAddress: session.includeServerAddress,
      rows
    }};
  }}

  function buildRefusedDto(sessionId) {{
    return {{
      sessionId,
      planRevision: 0,
      displayName: 'Legacy MultiMC',
      shapeLabel: 'MultiMC instance',
      version: '1.12.2',
      summary: '1 mapped · 1 omitted · 1 refused',
      mapped: 1,
      omitted: 1,
      refused: 1,
      publishable: false,
      scopeText: cfg.scopeText,
      blockedText: cfg.blockedText,
      worlds: [],
      screenshotsCount: 0,
      includeScreenshots: false,
      serverAddress: null,
      includeServerAddress: false,
      rows: [
        {{
          id: 'migration-row-0',
          label: 'Instance name',
          decision: 'mapped',
          decisionLabel: 'Mapped',
          value: 'Legacy MultiMC',
          reason: 'Mapped exactly.',
          accessibility: 'Instance name: Legacy MultiMC. Mapped exactly.'
        }},
        {{
          id: 'migration-row-1',
          label: 'Minecraft version',
          decision: 'refused',
          decisionLabel: 'Refused',
          value: '1.12.2',
          reason: '1.12.2 is not a supported version.',
          accessibility: 'Minecraft version: 1.12.2. 1.12.2 is not a supported version.'
        }},
        {{
          id: 'migration-row-2',
          label: 'options.txt',
          decision: 'omitted',
          decisionLabel: 'Omitted',
          value: 'Present',
          reason: 'Not carried in this slice.',
          accessibility: 'options.txt: Present. Not carried in this slice.'
        }}
      ]
    }};
  }}

  window.bridgeState = {{
    personalReads: 0,
    worldReads: 0,
    previewCalls: 0,
    toggleCalls: [],
    confirmCalls: [],
    cancelCalls: []
  }};

  window.__queueExternalImportPreview = (spec) => {{
    previewQueue.push(spec);
  }};

  window.__resolvePendingPicker = (value = null) => {{
    if (!pendingPickerResolve) throw new Error('No pending picker promise');
    const resolve = pendingPickerResolve;
    pendingPickerResolve = null;
    resolve(value);
  }};

  window.__simulateStalePlanRevision = () => {{
    if (!activeSession) throw new Error('No active import session');
    activeSession.planRevision += 1;
  }};

  window.__holdNextExternalImportConfirm = () => {{
    holdNextConfirm = true;
  }};

  window.__resolvePendingConfirm = () => {{
    if (!pendingConfirmResolve) throw new Error('No pending confirm promise');
    const resolve = pendingConfirmResolve;
    pendingConfirmResolve = null;
    resolve();
  }};

  window.__failNextPersonalRead = (message) => {{
    failNextPersonalReadError = message;
  }};

  window.__TAURI_INTERNALS__ = {{
    transformCallback: () => 1,
    async invoke(cmd, args = {{}}) {{
      switch (cmd) {{
        case 'plugin:event|listen':
          return 1;
        case 'apply_desktop_theme':
          return;
        case 'minecraft_account_status':
          return 'unsupported';
        case 'personal_library':
          window.bridgeState.personalReads += 1;
          if (failNextPersonalReadError !== null) {{
            const err = failNextPersonalReadError;
            failNextPersonalReadError = null;
            throw err;
          }}
          return clone(profiles);
        case 'open_library':
          return {{ state: 'ready' }};
        case 'is_comparison_review':
          return false;
        case 'read_screenshot_summary':
          return {{ listed: 0, incomplete: false, rows: [] }};
        case 'read_profile_icon':
          return null;
        case 'read_server_binding':
          return {{
            profileId: args.profileId,
            serverAddress: null,
            packSummary: null,
            readiness: 'noServer',
            readinessMessage: 'No saved address.'
          }};
        case 'read_instance_content':
          return {{
            profileId: args.profileId,
            mods: {{
              status: 'ready',
              inventory: {{ instancePresent: true, rows: [], totalCount: 0, notes: [] }}
            }},
            packs: {{
              status: 'ready',
              inventory: {{ gameRoot: 'present', folders: [] }}
            }}
          }};
        case 'read_home_order': return {{pinned:[],recent:[]}};
        case 'set_instance_pin': return {{pinned:[],recent:[]}};
        case 'touch_recent_instance': return {{pinned:[],recent:[]}};
        case 'read_library_folders':
          return {{ revision: null, folders: [] }};
        case 'read_library_mode':
          return {{ mode: 'worlds', issue: null }};
        case 'set_library_mode':
          return args.mode;
        case 'read_world_library':
          window.bridgeState.worldReads += 1;
          return {{
            worlds: clone(worlds),
            issues: [],
            recommendedKey: worlds[0]?.key ?? null
          }};
        case 'read_instance_targets':
          return {{
            profileId: args.profileId,
            revision: null,
            worlds: [],
            destinations: [],
            selected: null,
            worldIssue: null,
            missingLabels: []
          }};
        case 'read_world_preview':
          return {{
            profileId: args.profileId,
            visit: null,
            statusMessage: 'No verified visit'
          }};

        case 'preview_external_import': {{
          window.bridgeState.previewCalls += 1;
          const next = previewQueue.shift();
          if (!next) throw 'No queued preview fixture';
          if (next.kind === 'pickerCancel') {{
            return new Promise((resolve) => {{
              pendingPickerResolve = (val) => resolve(val);
            }});
          }}
          if (next.kind === 'refused') {{
            activeSession = {{
              sessionId: next.sessionId,
              planRevision: 0,
              publishable: false
            }};
            return buildRefusedDto(next.sessionId);
          }}
          if (next.kind === 'publishable') {{
            activeSession = {{
              sessionId: next.sessionId,
              planRevision: 0,
              publishable: true,
              displayName: next.displayName,
              shapeLabel: next.shapeLabel,
              version: next.version,
              worlds: clone(next.worlds ?? []),
              screenshotsCount: next.screenshotsCount ?? 0,
              includeScreenshots: false,
              serverAddress: next.serverAddress ?? null,
              includeServerAddress: false,
              confirmOutcome: next.confirmOutcome
            }};
            return buildPublishableDto(activeSession);
          }}
          throw 'Unexpected preview fixture kind: ' + next.kind;
        }}

        case 'toggle_external_import_option': {{
          window.bridgeState.toggleCalls.push(clone(args));
          if (!activeSession || activeSession.sessionId !== args.sessionId) {{
            throw 'This import preview is no longer active. Choose the instance folder again.';
          }}
          if (activeSession.planRevision !== args.planRevision) {{
            throw cfg.stalePlanRevision;
          }}
          const option = args.option;
          if (option.kind === 'world') {{
            const world = activeSession.worlds.find((w) => w.index === option.index);
            if (!world) throw 'This import option is unavailable for the selected instance.';
            if (world.selected !== args.selected) {{
              world.selected = args.selected;
              activeSession.planRevision += 1;
            }}
          }} else if (option.kind === 'screenshots') {{
            if (activeSession.screenshotsCount <= 0) {{
              throw 'This import option is unavailable for the selected instance.';
            }}
            if (activeSession.includeScreenshots !== args.selected) {{
              activeSession.includeScreenshots = args.selected;
              activeSession.planRevision += 1;
            }}
          }} else if (option.kind === 'serverAddress') {{
            if (activeSession.serverAddress === null) {{
              throw 'This import option is unavailable for the selected instance.';
            }}
            if (activeSession.includeServerAddress !== args.selected) {{
              activeSession.includeServerAddress = args.selected;
              activeSession.planRevision += 1;
            }}
          }} else {{
            throw 'Unknown option kind';
          }}
          return buildPublishableDto(activeSession);
        }}

        case 'confirm_external_import': {{
          window.bridgeState.confirmCalls.push(clone(args));
          if (!activeSession || activeSession.sessionId !== args.sessionId) {{
            throw 'This import preview is no longer active. Choose the instance folder again.';
          }}
          if (activeSession.planRevision !== args.planRevision) {{
            throw cfg.stalePlanRevision;
          }}
          if (!activeSession.publishable) {{
            throw cfg.blockedText;
          }}
          const session = activeSession;
          const finish = () => {{
            const outcome = session.confirmOutcome;
            const importedProfile = {{
              id: outcome.profileId,
              name: session.displayName,
              version: session.version,
              memoryMiB: 4096,
              windowWidth: 1280,
              windowHeight: 720,
              serverAddress: session.includeServerAddress ? session.serverAddress : undefined
            }};
            profiles.push(importedProfile);
            for (const w of session.worlds) {{
              if (w.selected) {{
                const dir = w.label.toLowerCase().replace(/[^a-z0-9]+/g, '-');
                worlds.push({{
                  key: outcome.profileId + ':' + dir,
                  id: {{ instance: outcome.profileId, directory: dir }},
                  displayName: w.label,
                  backing: 'local',
                  instanceName: session.displayName,
                  version: session.version,
                  loader: null,
                  selected: false,
                  issue: null,
                  launch: 'unavailable'
                }});
              }}
            }}
            activeSession = null;
            return {{
              profileId: outcome.profileId,
              displayName: session.displayName,
              version: session.version,
              libraryRefreshOk: outcome.libraryRefreshOk,
              libraryRefreshError: outcome.libraryRefreshError,
              message: outcome.message
            }};
          }};
          if (holdNextConfirm) {{
            holdNextConfirm = false;
            return new Promise((resolve) => {{
              pendingConfirmResolve = () => resolve(finish());
            }});
          }}
          return finish();
        }}

        case 'cancel_external_import': {{
          window.bridgeState.cancelCalls.push(clone(args));
          if (activeSession && activeSession.sessionId === args.sessionId) {{
            activeSession = null;
            return true;
          }}
          return false;
        }}

        default:
          throw Error('Unavailable in renderer fixture: ' + cmd);
      }}
    }}
  }};
}})();
"""


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def verify(page, origin: str) -> None:
    requests: list[str] = []
    errors: list[str] = []
    page.on("request", lambda req: requests.append(req.url))
    page.on("pageerror", lambda exc: errors.append(str(exc)))
    page.add_init_script(build_bridge_script())
    page.goto(origin)

    expect(page.get_by_role("searchbox", name="Search worlds")).to_be_visible()
    control = page.locator(".external-import-control")
    trigger = control.get_by_role("button", name="Import instance…", exact=True)
    expect(trigger).to_be_visible()
    expect(trigger).to_be_enabled()
    expect(trigger).to_have_attribute("aria-haspopup", "dialog")
    expect(trigger).to_have_attribute("aria-expanded", "false")

    # 1) Picker cancel: button enters Choosing folder…, stays disabled, then resets cleanly on null.
    page.evaluate("window.__queueExternalImportPreview({ kind: 'pickerCancel' })")
    trigger.click()
    choosing = control.get_by_role("button", name="Choosing folder…", exact=True)
    expect(choosing).to_be_visible()
    expect(choosing).to_be_disabled()
    expect(page.get_by_role("dialog")).to_have_count(0)
    assert page.evaluate("bridgeState.previewCalls") == 1

    page.evaluate("window.__resolvePendingPicker(null)")
    expect(trigger).to_be_focused()
    expect(trigger).to_be_visible()
    expect(trigger).to_be_enabled()
    expect(trigger).to_have_attribute("aria-expanded", "false")
    expect(page.get_by_role("dialog")).to_have_count(0)
    expect(control.get_by_role("status")).to_have_count(0)
    expect(control.get_by_role("alert")).to_have_count(0)
    assert page.evaluate("bridgeState.cancelCalls") == []

    # 2) Refusal: non-publishable preview shows refused row and blocked alert, disables confirm, cancels cleanly.
    page.evaluate(
        "window.__queueExternalImportPreview({ kind: 'refused', sessionId: %s })"
        % json.dumps(SESSION_REFUSED)
    )
    trigger.click()
    dialog = page.get_by_role("dialog", name="Import instance")
    expect(dialog).to_be_visible()
    expect(trigger).to_have_attribute("aria-expanded", "true")
    expect(trigger).to_be_disabled()

    expect(dialog.get_by_text("MultiMC instance · 1.12.2", exact=True)).to_be_visible()
    expect(dialog.get_by_role("heading", name="Legacy MultiMC", exact=True)).to_be_visible()
    expect(dialog.get_by_text("1 mapped · 1 omitted · 1 refused", exact=True)).to_be_visible()
    expect(dialog.get_by_text(SCOPE_TEXT, exact=True)).to_be_visible()

    refused_row = dialog.get_by_role(
        "listitem",
        name="Minecraft version: 1.12.2. 1.12.2 is not a supported version.",
        exact=True,
    )
    expect(refused_row).to_be_visible()
    expect(refused_row.get_by_text("Refused", exact=True)).to_be_visible()
    expect(refused_row.get_by_text("1.12.2 is not a supported version.", exact=True)).to_be_visible()

    mapped_row = dialog.get_by_role(
        "listitem",
        name="Instance name: Legacy MultiMC. Mapped exactly.",
        exact=True,
    )
    expect(mapped_row).to_be_visible()
    expect(mapped_row.get_by_text("Mapped exactly.", exact=True)).to_have_count(0)

    omitted_row = dialog.get_by_role(
        "listitem",
        name="options.txt: Present. Not carried in this slice.",
        exact=True,
    )
    expect(omitted_row).to_be_visible()
    expect(omitted_row.get_by_text("Not carried in this slice.", exact=True)).to_be_visible()

    expect(dialog.get_by_role("alert")).to_have_text(BLOCKED_TEXT)
    confirm_btn = dialog.get_by_role("button", name="Import instance", exact=True)
    cancel_btn = dialog.get_by_role("button", name="Cancel", exact=True)
    expect(confirm_btn).to_be_disabled()
    expect(cancel_btn).to_be_enabled()
    assert page.evaluate("bridgeState.confirmCalls") == []

    cancel_btn.click()
    expect(dialog).to_be_hidden()
    expect(trigger).to_be_enabled()
    expect(trigger).to_be_focused()
    assert page.evaluate("bridgeState.cancelCalls") == [{"sessionId": SESSION_REFUSED}]

    # 3) Stale toggle error reversion: both false->true and true->false revert on stale revision error.
    stale_spec = {
        "kind": "publishable",
        "sessionId": SESSION_STALE,
        "displayName": "Prism Stale Check",
        "shapeLabel": "Prism instance",
        "version": "1.21.4",
        "worlds": [{"index": 0, "label": "Harbour", "selected": False}],
        "screenshotsCount": 3,
        "serverAddress": "play.stale.example:25565",
        "confirmOutcome": {
            "profileId": IMPORTED_PROFILE_1,
            "libraryRefreshOk": True,
            "libraryRefreshError": None,
            "message": IMPORTED_MESSAGE,
        },
    }
    page.evaluate(f"window.__queueExternalImportPreview({json.dumps(stale_spec)})")
    trigger.click()
    expect(dialog).to_be_visible()

    world_box = dialog.get_by_role("checkbox", name=re.compile(r"^Include world Harbour\b"))
    shots_box = dialog.get_by_role("checkbox", name=re.compile(r"^Include screenshots \(3 files\)"))
    expect(world_box).not_to_be_checked()
    expect(shots_box).not_to_be_checked()

    # Valid opt-in advances revision 0 -> 1.
    world_box.click()
    expect(world_box).to_be_checked()
    expect(dialog.get_by_text("3 mapped · 2 omitted · 0 refused", exact=True)).to_be_visible()

    # Simulate an out-of-band revision bump (server revision becomes 2 while UI holds 1).
    page.evaluate("window.__simulateStalePlanRevision()")

    # Stale false -> true toggle rejects and keeps checkbox unchecked.
    shots_box.click()
    expect(dialog.get_by_role("alert")).to_have_text(STALE_PLAN_REVISION)
    expect(shots_box).not_to_be_checked()
    expect(world_box).to_be_checked()
    expect(dialog.get_by_text("3 mapped · 2 omitted · 0 refused", exact=True)).to_be_visible()
    assert page.evaluate("bridgeState.toggleCalls")[-1] == {
        "sessionId": SESSION_STALE,
        "planRevision": 1,
        "option": {"kind": "screenshots"},
        "selected": True,
    }

    # Stale true -> false toggle rejects and keeps checkbox checked.
    world_box.click()
    expect(dialog.get_by_role("alert")).to_have_text(STALE_PLAN_REVISION)
    expect(world_box).to_be_checked()
    expect(shots_box).not_to_be_checked()
    expect(dialog.get_by_text("3 mapped · 2 omitted · 0 refused", exact=True)).to_be_visible()
    assert page.evaluate("bridgeState.toggleCalls")[-1] == {
        "sessionId": SESSION_STALE,
        "planRevision": 1,
        "option": {"kind": "world", "index": 0},
        "selected": False,
    }

    # Escape closes and cancels when not importing, restoring focus to the trigger.
    page.keyboard.press("Escape")
    expect(dialog).to_be_hidden()
    expect(trigger).to_be_enabled()
    expect(trigger).to_be_focused()
    assert page.evaluate("bridgeState.cancelCalls") == [
        {"sessionId": SESSION_REFUSED},
        {"sessionId": SESSION_STALE},
    ]

    # 4) Opt-in + Confirm protects close + Successful refresh.
    success_spec = {
        "kind": "publishable",
        "sessionId": SESSION_SUCCESS,
        "displayName": "Prism Coast",
        "shapeLabel": "Prism instance",
        "version": "1.21.4",
        "worlds": [
            {"index": 0, "label": "Harbour", "selected": False},
            {"index": 1, "label": "Meadow", "selected": False},
        ],
        "screenshotsCount": 3,
        "serverAddress": "play.coast.example:25565",
        "confirmOutcome": {
            "profileId": IMPORTED_PROFILE_1,
            "libraryRefreshOk": True,
            "libraryRefreshError": None,
            "message": IMPORTED_MESSAGE,
        },
    }
    page.evaluate(f"window.__queueExternalImportPreview({json.dumps(success_spec)})")
    trigger.click()
    expect(dialog).to_be_visible()
    expect(dialog.get_by_text("2 mapped · 3 omitted · 0 refused", exact=True)).to_be_visible()

    harbour_box = dialog.get_by_role("checkbox", name=re.compile(r"^Include world Harbour\b"))
    meadow_box = dialog.get_by_role("checkbox", name=re.compile(r"^Include world Meadow\b"))
    shots_box = dialog.get_by_role("checkbox", name=re.compile(r"^Include screenshots \(3 files\)"))
    server_box = dialog.get_by_role(
        "checkbox",
        name=re.compile(r"^Include server address \(play\.coast\.example:25565\)"),
    )

    expect(harbour_box).not_to_be_checked()
    expect(meadow_box).not_to_be_checked()
    expect(shots_box).not_to_be_checked()
    expect(server_box).not_to_be_checked()

    harbour_box.click()
    expect(harbour_box).to_be_checked()
    expect(meadow_box).not_to_be_checked()
    expect(dialog.get_by_text("3 mapped · 2 omitted · 0 refused", exact=True)).to_be_visible()
    expect(
        dialog.get_by_role("listitem", name="Worlds: Harbour. Mapped exactly.", exact=True)
    ).to_be_visible()

    shots_box.click()
    expect(shots_box).to_be_checked()
    expect(dialog.get_by_text("4 mapped · 1 omitted · 0 refused", exact=True)).to_be_visible()
    expect(
        dialog.get_by_role("listitem", name="Screenshots: 3 files. Mapped exactly.", exact=True)
    ).to_be_visible()

    server_box.click()
    expect(server_box).to_be_checked()
    expect(dialog.get_by_text("5 mapped · 0 omitted · 0 refused", exact=True)).to_be_visible()
    expect(
        dialog.get_by_role(
            "listitem",
            name="Server address: play.coast.example:25565. Mapped exactly.",
            exact=True,
        )
    ).to_be_visible()

    personal_reads_before = page.evaluate("bridgeState.personalReads")
    world_reads_before = page.evaluate("bridgeState.worldReads")
    cancels_before_confirm = len(page.evaluate("bridgeState.cancelCalls"))

    page.evaluate("window.__holdNextExternalImportConfirm()")
    confirm_btn.click()

    # Confirm protects close: controls lock, Escape and scrim click do not dismiss or cancel.
    importing_btn = dialog.get_by_role("button", name="Importing…", exact=True)
    expect(importing_btn).to_be_visible()
    expect(importing_btn).to_be_disabled()
    expect(cancel_btn).to_be_disabled()
    expect(harbour_box).to_be_disabled()
    expect(shots_box).to_be_disabled()
    expect(server_box).to_be_disabled()
    assert page.evaluate("bridgeState.confirmCalls") == [
        {"sessionId": SESSION_SUCCESS, "planRevision": 3}
    ]

    page.keyboard.press("Escape")
    expect(dialog).to_be_visible()
    expect(importing_btn).to_be_visible()

    page.mouse.click(8, 8)
    expect(dialog).to_be_visible()
    expect(importing_btn).to_be_visible()
    assert len(page.evaluate("bridgeState.cancelCalls")) == cancels_before_confirm

    # Finish confirm and verify successful refresh updates Worlds and Instances.
    page.evaluate("window.__resolvePendingConfirm()")
    expect(dialog).to_be_hidden()
    expect(control.get_by_role("status")).to_have_text(IMPORTED_MESSAGE)
    expect(control.get_by_role("alert")).to_have_count(0)
    expect(trigger).to_be_enabled()
    expect(trigger).to_have_attribute("aria-expanded", "false")
    expect(trigger).to_be_focused()
    assert page.evaluate("bridgeState.personalReads") == personal_reads_before + 1
    assert page.evaluate("bridgeState.worldReads") == world_reads_before + 1
    assert len(page.evaluate("bridgeState.cancelCalls")) == cancels_before_confirm

    expect(
        page.get_by_role("list", name="All worlds").get_by_role(
            "button", name=re.compile(r"^Harbour\b")
        )
    ).to_be_visible()
    page.get_by_role("button", name="Instances", exact=True).click()
    expect(
        page.get_by_role("navigation", name="Library", exact=True).get_by_role(
            "button", name=re.compile(r"^Prism Coast\b")
        )
    ).to_be_visible()

    # 5a) Reload-required: backend reports libraryRefreshOk = false with refresh detail.
    reload_backend_spec = {
        "kind": "publishable",
        "sessionId": SESSION_RELOAD_BACKEND,
        "displayName": "MultiMC Reload Backend",
        "shapeLabel": "MultiMC instance",
        "version": "1.21.1",
        "worlds": [],
        "screenshotsCount": 0,
        "serverAddress": None,
        "confirmOutcome": {
            "profileId": IMPORTED_PROFILE_2,
            "libraryRefreshOk": False,
            "libraryRefreshError": BACKEND_REFRESH_ERROR,
            "message": RELOAD_REQUIRED_MESSAGE,
        },
    }
    page.evaluate(f"window.__queueExternalImportPreview({json.dumps(reload_backend_spec)})")
    trigger.click()
    expect(dialog).to_be_visible()
    confirm_btn.click()

    expect(dialog).to_be_hidden()
    expect(control.get_by_role("status")).to_have_count(0)
    expect(control.get_by_role("alert")).to_have_text(
        f"{RELOAD_REQUIRED_MESSAGE} {BACKEND_REFRESH_ERROR}"
    )
    expect(trigger).to_be_disabled()
    page.get_by_role("button", name="Reload personal profiles", exact=True).click()
    expect(trigger).to_be_enabled()

    # 5b) Reload-required: frontend personal_library refresh fails inside onChanged().
    reload_frontend_spec = {
        "kind": "publishable",
        "sessionId": SESSION_RELOAD_FRONTEND,
        "displayName": "Prism Reload Frontend",
        "shapeLabel": "Prism instance",
        "version": "1.21.4",
        "worlds": [],
        "screenshotsCount": 0,
        "serverAddress": None,
        "confirmOutcome": {
            "profileId": IMPORTED_PROFILE_3,
            "libraryRefreshOk": True,
            "libraryRefreshError": None,
            "message": IMPORTED_MESSAGE,
        },
    }
    page.evaluate(f"window.__queueExternalImportPreview({json.dumps(reload_frontend_spec)})")
    page.evaluate(f"window.__failNextPersonalRead({json.dumps(FRONTEND_REFRESH_ERROR)})")
    trigger.click()
    expect(dialog).to_be_visible()
    confirm_btn.click()

    expect(dialog).to_be_hidden()
    expect(control.get_by_role("status")).to_have_count(0)
    expect(control.get_by_role("alert")).to_have_text(RELOAD_REQUIRED_MESSAGE)
    expect(trigger).to_be_disabled()

    personal_alert = page.get_by_role("alert").filter(
        has=page.get_by_role("heading", name="Personal profiles need attention", exact=True)
    )
    expect(personal_alert).to_be_visible()
    expect(personal_alert.get_by_text(FRONTEND_REFRESH_ERROR, exact=True)).to_be_visible()

    personal_alert.get_by_role("button", name="Reload personal profiles", exact=True).click()
    expect(personal_alert).to_have_count(0)
    expect(trigger).to_be_enabled()
    expect(
        page.get_by_role("navigation", name="Library", exact=True).get_by_role(
            "button", name=re.compile(r"^Prism Reload Frontend\b")
        )
    ).to_be_visible()

    assert not errors, errors
    assert not page.locator("video,audio").count()
    assert not [url for url in requests if not url.startswith(origin)], requests


if __name__ == "__main__":
    directory = Path(__file__).resolve().parents[1] / "dist"
    if not (directory / "index.html").is_file():
        raise SystemExit("dist/index.html missing; build the frontend before running this check")
    with ThreadingHTTPServer(("127.0.0.1", 0), partial(Quiet, directory=directory)) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with sync_playwright() as pw:
                browser = pw.chromium.launch()
                page = browser.new_page(viewport=dict(width=1040, height=760))
                page.set_default_timeout(6000)
                verify(page, f"http://127.0.0.1:{server.server_port}/")
                print("ExternalImport renderer checks passed")
                browser.close()
        finally:
            server.shutdown()
