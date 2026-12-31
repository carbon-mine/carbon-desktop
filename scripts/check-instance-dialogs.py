"""Exercise ProfileIcon and TargetEditor dialogs through Overview with synthetic DTOs and no network."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
import base64
import json
import re
import struct
import zlib

from playwright.sync_api import expect, sync_playwright


def png_data_url(red: int, green: int, blue: int) -> str:
    """Build a minimal valid 1x1 RGB PNG data URL."""
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)
    raw = bytes([0, red, green, blue])
    idat = zlib.compress(raw)
    payload = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", idat)
        + chunk(b"IEND", b"")
    )
    return "data:image/png;base64," + base64.b64encode(payload).decode("ascii")


PROFILE_ID = "0ddfed53-76d4-47f4-ab31-8cd392aa4a03"
REV_1 = "11111111-1111-4111-8111-111111111111"
REV_2 = "22222222-2222-4222-9222-222222222222"
REV_3 = "33333333-3333-4333-a333-333333333333"
REV_4 = "44444444-4444-4444-b444-444444444444"
DEST_1_ID = "55555555-5555-4555-8555-555555555555"
DEST_2_ID = "66666666-6666-4666-9666-666666666666"
IMPORT_ID_1 = "77777777-7777-4777-a777-777777777777"
IMPORT_ID_2 = "88888888-8888-4888-b888-888888888888"
IMPORT_SHA256 = "0123456789abcdef" * 4

STALE_ICON_ERROR = (
    "This instance\u2019s icon changed in another window. Reopen the picker to use the latest choice."
)
STALE_TARGET_ERROR = "Launch targets changed in another window. Refresh the list and try again."

ICON_CHOICES = [
    {"id": "block", "label": "Grass Block", "dataUrl": png_data_url(88, 168, 72)},
    {"id": "fox", "label": "Fox", "dataUrl": png_data_url(218, 118, 42)},
    {"id": "pine", "label": "Pine", "dataUrl": png_data_url(48, 112, 68)},
    {"id": "beacon", "label": "Beacon", "dataUrl": png_data_url(118, 224, 214)},
]


def build_bridge_script() -> str:
    config = {
        "profileId": PROFILE_ID,
        "revisions": [REV_1, REV_2, REV_3, REV_4],
        "dest1Id": DEST_1_ID,
        "dest2Id": DEST_2_ID,
        "importIds": [IMPORT_ID_1, IMPORT_ID_2],
        "importSha256": IMPORT_SHA256,
        "staleIconError": STALE_ICON_ERROR,
        "staleTargetError": STALE_TARGET_ERROR,
        "choices": ICON_CHOICES,
    }
    return f"""
(() => {{
  const cfg = {json.dumps(config)};
  const id = cfg.profileId;
  const profile = {{
    id,
    name: 'Test instance',
    version: '1.21.1',
    memoryMiB: 2048,
    windowWidth: 1280,
    windowHeight: 720
  }};
  const world = {{
    key: id + ':sample',
    id: {{ instance: id, directory: 'sample' }},
    displayName: 'Sample world',
    backing: 'local',
    instanceName: profile.name,
    version: profile.version,
    loader: null,
    selected: true,
    issue: null,
    launch: 'unavailable'
  }};

  const choicesById = new Map(cfg.choices.map((item) => [item.id, item]));
  let savedIconId = null;

  let targets = {{
    profileId: id,
    revision: cfg.revisions[0],
    worlds: [{{
      worldKey: id + ':sample',
      directory: 'sample',
      name: 'Sample world',
      key: {{ kind: 'world', id: 'sample' }}
    }}],
    destinations: [{{
      id: cfg.dest1Id,
      name: 'Harbour SMP',
      address: 'play.harbour.example:25565'
    }}],
    selected: {{ kind: 'world', id: 'sample' }},
    worldIssue: null,
    missingLabels: []
  }};

  let importPreviewIndex = 0;
  let stagedImportId = null;

  function clone(value) {{
    return JSON.parse(JSON.stringify(value));
  }}

  function currentIconDto() {{
    const auto = choicesById.get('block');
    const resolved = savedIconId !== null ? choicesById.get(savedIconId) : null;
    const shown = resolved ?? auto;
    return {{
      profileId: id,
      savedIconId,
      unavailableChoice: savedIconId !== null && !resolved,
      iconId: shown.id,
      label: shown.label,
      dataUrl: shown.dataUrl,
      automaticId: auto.id,
      automaticLabel: auto.label
    }};
  }}

  window.bridgeState = {{
    iconPickerReads: 0,
    iconSaves: [],
    targetReads: 0,
    targetChanges: [],
    importPreviews: [],
    importCancels: [],
    importConfirms: []
  }};

  window.__simulateExternalIconChange = (nextIconId) => {{
    savedIconId = nextIconId;
  }};

  window.__simulateExternalTargetChange = () => {{
    targets = {{
      ...clone(targets),
      revision: cfg.revisions[1],
      destinations: [{{
        id: cfg.dest1Id,
        name: 'Harbour External',
        address: 'external.harbour.example:25565'
      }}]
    }};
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
          return [clone(profile)];
        case 'open_library':
          return {{ state: 'ready' }};
        case 'is_comparison_review':
          return false;
        case 'read_screenshot_summary':
          return {{ listed: 0, incomplete: false, rows: [] }};
        case 'read_home_order': return {{pinned:[],recent:[]}};
        case 'set_instance_pin': return {{pinned:[],recent:[]}};
        case 'touch_recent_instance': return {{pinned:[],recent:[]}};
        case 'read_library_folders':
          return {{ revision: null, folders: [] }};
        case 'read_library_mode':
          return {{ mode: 'worlds', issue: null }};
        case 'read_world_library':
          return {{ worlds: [clone(world)], issues: [], recommendedKey: world.key }};
        case 'read_world_preview':
          return {{
            profileId: id,
            visit: null,
            statusMessage: 'No verified world visit recorded for this instance.'
          }};
        case 'read_instance_targets':
          if (args.profileId !== id) throw 'Invalid profile identity. Reload the profile library.';
          return clone(targets);
        case 'read_profile_icon':
          if (args.profileId !== id) throw 'Invalid profile identity. Reload the profile library.';
          return currentIconDto();
        case 'read_profile_icon_picker':
          if (args.profileId !== id) throw 'Invalid profile identity. Reload the profile library.';
          window.bridgeState.iconPickerReads += 1;
          return {{
            profile: currentIconDto(),
            choices: clone(cfg.choices)
          }};
        case 'save_profile_icon':
          if (args.profileId !== id) throw 'Invalid profile identity. Reload the profile library.';
          window.bridgeState.iconSaves.push(clone(args));
          if ((args.expectedIconId ?? null) !== savedIconId) {{
            throw cfg.staleIconError;
          }}
          if (args.choice !== null && !choicesById.has(args.choice)) {{
            throw 'Choose an icon from the built-in collection.';
          }}
          savedIconId = args.choice ?? null;
          return currentIconDto();
        case 'read_target_editor':
          if (args.profileId !== id) throw 'Invalid profile identity. Reload the profile library.';
          window.bridgeState.targetReads += 1;
          return clone(targets);
        case 'change_instance_target': {{
          if (args.profileId !== id) throw 'Invalid profile identity. Reload the profile library.';
          window.bridgeState.targetChanges.push(clone(args));
          if ((args.expectedRevision ?? null) !== targets.revision) {{
            throw cfg.staleTargetError;
          }}
          const action = args.action;
          if (action.kind === 'saveDestination') {{
            const name = action.name.trim();
            const address = action.address.trim();
            if (!name || !address) throw 'Enter a destination name and server address.';
            const next = clone(targets);
            if (action.id === null) {{
              next.revision = cfg.revisions[3];
              next.destinations.push({{ id: cfg.dest2Id, name, address }});
            }} else {{
              const existing = next.destinations.find((item) => item.id === action.id);
              if (!existing) throw 'Invalid destination identity. Refresh the target list.';
              existing.name = name;
              existing.address = address;
              next.revision = cfg.revisions[2];
            }}
            targets = next;
            return {{ targets: clone(targets), message: 'Destination saved.' }};
          }}
          throw 'Unexpected target action in fixture: ' + JSON.stringify(action);
        }}
        case 'preview_servers_dat_import': {{
          if (args.profileId !== id) throw 'Invalid profile identity. Reload the profile library.';
          const importId = cfg.importIds[importPreviewIndex++];
          stagedImportId = importId;
          window.bridgeState.importPreviews.push({{ profileId: args.profileId, importId }});
          return {{
            importId,
            profileId: id,
            expectedRevision: targets.revision,
            sha256: cfg.importSha256,
            imported: 2,
            skipped: 1,
            listed: 3,
            summaryMessage: '2 servers ready to import, 1 already saved.',
            previewEntries: [
              {{ name: 'Imported North', address: 'north.example.org:25565' }},
              {{ name: 'Imported South', address: 'south.example.org:25565' }}
            ],
            omittedPreviewCount: 0
          }};
        }}
        case 'cancel_servers_dat_import':
          if (args.importId !== stagedImportId) {{
            throw 'Invalid import preview identity. Preview the servers file again.';
          }}
          window.bridgeState.importCancels.push(clone(args));
          stagedImportId = null;
          return true;
        case 'confirm_servers_dat_import':
          window.bridgeState.importConfirms.push(clone(args));
          throw 'Import confirmation should not run during cancel checks.';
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

    # Confirm both dialogs are exposed inside the active Overview tabpanel.
    overview_tab = page.get_by_role("tab", name="Overview", exact=True)
    expect(overview_tab).to_have_attribute("aria-selected", "true")
    overview = page.get_by_role("tabpanel", name="Overview")
    expect(overview).to_be_visible()

    icon_trigger = overview.get_by_role("button", name="Change icon (current: Grass Block)", exact=True)
    targets_trigger = overview.get_by_role("button", name="Targets…", exact=True)
    expect(icon_trigger).to_be_visible()
    expect(targets_trigger).to_be_visible()
    expect(icon_trigger.locator("img")).to_have_attribute("src", ICON_CHOICES[0]["dataUrl"])

    # 1) ProfileIcon: keyboard navigation + Ctrl+S keyboard save.
    icon_trigger.click()
    icon_dialog = page.get_by_role("dialog", name="Choose instance icon")
    expect(icon_dialog).to_be_visible()
    block_tile = icon_dialog.get_by_role("radio", name="Grass Block", exact=True)
    fox_tile = icon_dialog.get_by_role("radio", name="Fox", exact=True)
    pine_tile = icon_dialog.get_by_role("radio", name="Pine", exact=True)
    save_icon_btn = icon_dialog.get_by_role("button", name="Save icon", exact=True)

    expect(block_tile).to_be_focused()
    expect(icon_dialog.get_by_text("Preview: Grass Block", exact=True)).to_be_visible()
    expect(icon_dialog.get_by_text("Default", exact=True)).to_be_visible()
    expect(save_icon_btn).to_be_disabled()

    block_tile.press("ArrowRight")
    expect(fox_tile).to_be_focused()
    expect(fox_tile).to_have_attribute("aria-checked", "true")
    expect(icon_dialog.get_by_text("Preview: Fox", exact=True)).to_be_visible()
    expect(save_icon_btn).to_be_enabled()

    page.keyboard.press("Control+s")
    expect(icon_dialog).to_be_hidden()

    fox_trigger = overview.get_by_role("button", name="Change icon (current: Fox)", exact=True)
    expect(fox_trigger).to_be_visible()
    expect(fox_trigger).to_be_focused()
    expect(fox_trigger.locator("img")).to_have_attribute("src", ICON_CHOICES[1]["dataUrl"])
    assert page.evaluate("bridgeState.iconSaves") == [
        {"profileId": PROFILE_ID, "expectedIconId": None, "choice": "fox"}
    ]

    # 2) ProfileIcon: stale icon save error and Cancel recovery.
    fox_trigger.click()
    expect(icon_dialog).to_be_visible()
    expect(fox_tile).to_be_focused()
    expect(fox_tile).to_have_attribute("aria-checked", "true")
    expect(save_icon_btn).to_be_disabled()

    fox_tile.press("ArrowRight")
    expect(pine_tile).to_be_focused()
    expect(pine_tile).to_have_attribute("aria-checked", "true")
    expect(save_icon_btn).to_be_enabled()

    page.evaluate("window.__simulateExternalIconChange('beacon')")
    page.keyboard.press("Control+s")

    expect(icon_dialog).to_be_visible()
    expect(icon_dialog.get_by_role("alert")).to_have_text(STALE_ICON_ERROR)
    expect(pine_tile).to_have_attribute("aria-checked", "true")
    assert page.evaluate("bridgeState.iconSaves")[-1] == {
        "profileId": PROFILE_ID,
        "expectedIconId": "fox",
        "choice": "pine",
    }

    icon_dialog.get_by_role("button", name="Cancel", exact=True).click()
    expect(icon_dialog).to_be_hidden()
    expect(fox_trigger).to_be_focused()
    expect(fox_trigger.locator("img")).to_have_attribute("src", ICON_CHOICES[1]["dataUrl"])

    # Reopening reflects the external Beacon icon, and Escape cancels without saving.
    fox_trigger.click()
    expect(icon_dialog).to_be_visible()
    beacon_tile = icon_dialog.get_by_role("radio", name="Beacon", exact=True)
    expect(beacon_tile).to_be_focused()
    expect(beacon_tile).to_have_attribute("aria-checked", "true")
    icon_dialog.get_by_role("button", name="Use default", exact=True).click()
    expect(icon_dialog.get_by_text("Default", exact=True)).to_be_visible()
    page.keyboard.press("Escape")
    expect(icon_dialog).to_be_hidden()
    beacon_trigger = overview.get_by_role("button", name="Change icon (current: Beacon)", exact=True)
    expect(beacon_trigger).to_be_focused()
    assert len(page.evaluate("bridgeState.iconSaves")) == 2

    # 3) TargetEditor: open from Overview, stale destination save error and Cancel.
    targets_trigger.click()
    target_dialog = page.get_by_role("dialog", name="Launch targets")
    expect(target_dialog).to_be_visible()
    expect(target_dialog.get_by_text("Sample world", exact=True)).to_be_visible()
    expect(target_dialog.get_by_text("Harbour SMP", exact=True)).to_be_visible()
    expect(target_dialog.get_by_text("Address: play.harbour.example:25565", exact=True)).to_be_visible()

    edit_harbour = target_dialog.get_by_role(
        "button",
        name="Edit Harbour SMP, Address: play.harbour.example:25565",
        exact=True,
    )
    edit_harbour.click()

    name_input = target_dialog.get_by_label("Destination name", exact=True)
    address_input = target_dialog.get_by_label("Server address", exact=True)
    expect(name_input).to_be_focused()
    expect(name_input).to_have_value("Harbour SMP")
    expect(address_input).to_have_value("play.harbour.example:25565")

    name_input.fill("Harbour Stale Draft")
    address_input.fill("stale.harbour.example:25566")
    reads_before_stale = page.evaluate("bridgeState.targetReads")
    page.evaluate("window.__simulateExternalTargetChange()")
    address_input.press("Enter")

    expect(target_dialog.get_by_role("alert")).to_have_text(
        f"{STALE_TARGET_ERROR} Your draft is still here. Cancel edit to review the saved targets."
    )
    expect(name_input).to_have_value("Harbour Stale Draft")
    expect(address_input).to_have_value("stale.harbour.example:25566")
    assert page.evaluate("bridgeState.targetReads") == reads_before_stale
    assert page.evaluate("bridgeState.targetChanges")[-1] == {
        "profileId": PROFILE_ID,
        "expectedRevision": REV_1,
        "action": {
            "kind": "saveDestination",
            "id": DEST_1_ID,
            "name": "Harbour Stale Draft",
            "address": "stale.harbour.example:25566",
        },
    }

    target_dialog.get_by_role("button", name="Cancel", exact=True).click()
    expect(target_dialog).to_be_visible()
    expect(target_dialog.get_by_role("alert")).to_have_count(0)
    assert page.evaluate("bridgeState.targetReads") == reads_before_stale + 1

    edit_external = target_dialog.get_by_role(
        "button",
        name="Edit Harbour External, Address: external.harbour.example:25565",
        exact=True,
    )
    expect(edit_external).to_be_visible()
    expect(edit_external).to_be_focused()

    # 4) TargetEditor: edit existing destination and add a new destination.
    edit_external.click()
    expect(name_input).to_be_focused()
    expect(name_input).to_have_value("Harbour External")
    name_input.fill("Harbour Final")
    address_input.fill("final.harbour.example:25570")
    target_dialog.get_by_role("button", name="Save destination", exact=True).click()

    expect(target_dialog.get_by_role("status")).to_have_text("Destination saved.")
    edit_final = target_dialog.get_by_role(
        "button",
        name="Edit Harbour Final, Address: final.harbour.example:25570",
        exact=True,
    )
    expect(edit_final).to_be_visible()
    expect(edit_final).to_be_enabled()
    assert page.evaluate("bridgeState.targetChanges")[-1] == {
        "profileId": PROFILE_ID,
        "expectedRevision": REV_2,
        "action": {
            "kind": "saveDestination",
            "id": DEST_1_ID,
            "name": "Harbour Final",
            "address": "final.harbour.example:25570",
        },
    }

    add_btn = target_dialog.get_by_role("button", name="Add destination", exact=True)
    add_btn.click()
    expect(name_input).to_be_focused()
    expect(name_input).to_have_value("")
    name_input.fill("Coast Creative")
    address_input.fill("creative.example.org")
    address_input.press("Enter")

    expect(target_dialog.get_by_text("Coast Creative", exact=True)).to_be_visible()
    expect(target_dialog.get_by_text("Address: creative.example.org", exact=True)).to_be_visible()
    expect(add_btn).to_be_enabled()
    assert page.evaluate("bridgeState.targetChanges")[-1] == {
        "profileId": PROFILE_ID,
        "expectedRevision": REV_3,
        "action": {
            "kind": "saveDestination",
            "id": None,
            "name": "Coast Creative",
            "address": "creative.example.org",
        },
    }

    # 5) TargetEditor: servers.dat import preview and cancel (Cancel button + Escape).
    import_btn = target_dialog.get_by_role("button", name="Import servers…", exact=True)
    import_btn.click()
    preview = target_dialog.get_by_role("region", name="Import saved servers preview")
    expect(preview).to_be_visible()
    expect(preview.get_by_text("2 servers ready to import, 1 already saved.", exact=True)).to_be_visible()
    expect(preview.get_by_text(IMPORT_SHA256, exact=True)).to_be_visible()
    expect(preview.get_by_text("Imported North", exact=True)).to_be_visible()
    expect(preview.get_by_text("Imported South", exact=True)).to_be_visible()
    expect(target_dialog.get_by_role("button", name="Import 2 servers", exact=True)).to_be_enabled()

    target_dialog.get_by_role("button", name="Cancel", exact=True).click()
    expect(preview).to_be_hidden()
    expect(target_dialog).to_be_visible()
    expect(import_btn).to_be_focused()
    expect(target_dialog.get_by_text("Imported North", exact=True)).to_have_count(0)
    assert page.evaluate("bridgeState.importCancels") == [{"importId": IMPORT_ID_1}]
    assert page.evaluate("bridgeState.importConfirms") == []

    # Open a second preview and cancel via Escape without closing Launch targets.
    import_btn.press("Enter")
    expect(preview).to_be_visible()
    page.keyboard.press("Escape")
    expect(preview).to_be_hidden()
    expect(target_dialog).to_be_visible()
    expect(import_btn).to_be_focused()
    assert page.evaluate("bridgeState.importCancels") == [
        {"importId": IMPORT_ID_1},
        {"importId": IMPORT_ID_2},
    ]
    assert page.evaluate("bridgeState.importConfirms") == []

    target_dialog.get_by_role("button", name="Close", exact=True).click()
    expect(target_dialog).to_be_hidden()
    expect(targets_trigger).to_be_focused()

    # Verify Overview destination list refreshed with edited destinations and none from cancelled imports.
    overview.get_by_role("button", name=re.compile(r"^Servers\b")).click()
    expect(overview.get_by_text("Harbour Final", exact=True)).to_be_visible()
    expect(overview.get_by_text("Coast Creative", exact=True)).to_be_visible()
    expect(overview.get_by_text("Imported North", exact=True)).to_have_count(0)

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
                print("ProfileIcon and TargetEditor Overview dialog checks passed")
                browser.close()
        finally:
            server.shutdown()
