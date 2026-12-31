"""Exercise built FolderManager.svelte flows with a synthetic mutable fixture and no network."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
import json
import re

from playwright.sync_api import expect, sync_playwright

PROFILE_1_ID = "0ddfed53-76d4-47f4-ab31-8cd392aa4a03"
PROFILE_2_ID = "1ee0fe64-87e5-4805-bc42-9de4a3bb5b14"

SURVIVAL_ID = "2f7e7526-f5b7-4a73-9286-7a20d70dddf6"
CREATIVE_ID = "36ef155f-87b6-448b-8213-d8cf0161d8ab"
MODPACKS_ID = "47f02660-98c7-459c-9324-e9df1272e9bc"
EXTERNAL_ID = "58013771-a9d8-46ad-a435-fae02383facd"
RETRY_ID = "69124882-bae9-47be-b546-0bf134940bde"

REV_INITIAL = "11111111-1111-4111-8111-111111111111"
REV_SEQUENCE = [
    "22222222-2222-4222-9222-222222222222",
    "33333333-3333-4333-a333-333333333333",
    "44444444-4444-4444-b444-444444444444",
    "55555555-5555-4555-8555-555555555555",
    "66666666-6666-4666-9666-666666666666",
    "77777777-7777-4777-a777-777777777777",
    "88888888-8888-4888-b888-888888888888",
]
REV_EXTERNAL = "99999999-9999-4999-8999-999999999999"

STALE_FOLDER_ERROR = (
    "Folders changed in another window. Refresh the library and try again."
)


def build_bridge_script() -> str:
    config = {
        "profile1Id": PROFILE_1_ID,
        "profile2Id": PROFILE_2_ID,
        "survivalId": SURVIVAL_ID,
        "creativeId": CREATIVE_ID,
        "createdFolderIds": [MODPACKS_ID, RETRY_ID],
        "externalFolderId": EXTERNAL_ID,
        "initialRevision": REV_INITIAL,
        "revisions": REV_SEQUENCE,
        "externalRevision": REV_EXTERNAL,
        "staleError": STALE_FOLDER_ERROR,
    }
    return f"""
(() => {{
  const cfg = {json.dumps(config)};
  const profiles = [
    {{
      id: cfg.profile1Id,
      name: 'Test instance',
      version: '1.21.1',
      memoryMiB: 2048,
      windowWidth: 1280,
      windowHeight: 720
    }},
    {{
      id: cfg.profile2Id,
      name: 'Second instance',
      version: '1.21.4',
      memoryMiB: 4096,
      windowWidth: 1280,
      windowHeight: 720
    }}
  ];
  const world = {{
    key: cfg.profile1Id + ':sample',
    id: {{ instance: cfg.profile1Id, directory: 'sample' }},
    displayName: 'Sample world',
    backing: 'local',
    instanceName: profiles[0].name,
    version: profiles[0].version,
    loader: null,
    selected: true,
    issue: null,
    launch: 'unavailable'
  }};

  let revCursor = 0;
  let createdCursor = 0;
  let folderState = {{
    revision: cfg.initialRevision,
    folders: [
      {{
        id: cfg.survivalId,
        scope: 'instances',
        label: 'Survival',
        members: [{{ kind: 'instance', id: cfg.profile1Id }}]
      }},
      {{
        id: cfg.creativeId,
        scope: 'instances',
        label: 'Creative',
        members: []
      }}
    ]
  }};

  function clone(value) {{
    return JSON.parse(JSON.stringify(value));
  }}

  function memberKey(member) {{
    return member.kind === 'instance'
      ? member.id
      : JSON.stringify([member.instance, member.directory]);
  }}

  function resolveMember(member) {{
    if (member.kind === 'instance') {{
      return profiles.some((profile) => profile.id === member.id)
        ? 'resolved'
        : 'missing';
    }}
    return member.instance === cfg.profile1Id && member.directory === 'sample'
      ? 'resolved'
      : 'missing';
  }}

  function snapshot() {{
    return {{
      revision: folderState.revision,
      folders: folderState.folders.map((folder) => ({{
        id: folder.id,
        scope: folder.scope,
        label: folder.label,
        members: folder.members.map((member) => ({{
          member: clone(member),
          resolution: resolveMember(member)
        }}))
      }}))
    }};
  }}

  function normalizeLabel(raw) {{
    const label = String(raw ?? '').trim();
    if (!label || label.length > 80 || /[\\u0000-\\u001f\\u007f]/.test(label)) {{
      throw 'Enter a folder name from 1 to 80 characters without control characters.';
    }}
    return label;
  }}

  function labelTaken(scope, label, exceptId) {{
    const lowered = label.toLowerCase();
    return folderState.folders.some(
      (folder) =>
        folder.scope === scope &&
        folder.id !== exceptId &&
        folder.label.toLowerCase() === lowered
    );
  }}

  function nextRevision() {{
    if (revCursor >= cfg.revisions.length) {{
      throw 'Exhausted synthetic revision pool in fixture.';
    }}
    return cfg.revisions[revCursor++];
  }}

  function applyFolderAction(action) {{
    const before = JSON.stringify(folderState.folders);
    if (action.kind === 'create') {{
      const label = normalizeLabel(action.label);
      if (labelTaken(action.scope, label, null)) {{
        throw `A folder named "${{label}}" already exists in this mode. Choose a different name.`;
      }}
      const id = cfg.createdFolderIds[createdCursor++];
      if (!id) throw 'Exhausted synthetic folder IDs in fixture.';
      folderState.folders.push({{
        id,
        scope: action.scope,
        label,
        members: []
      }});
    }} else if (action.kind === 'rename') {{
      const label = normalizeLabel(action.label);
      const target = folderState.folders.find((folder) => folder.id === action.id);
      if (!target) throw 'This folder no longer exists. Refresh the library.';
      if (labelTaken(target.scope, label, target.id)) {{
        throw `A folder named "${{label}}" already exists in this mode. Choose a different name.`;
      }}
      target.label = label;
    }} else if (action.kind === 'reorder') {{
      const target = folderState.folders.find((folder) => folder.id === action.id);
      if (!target) throw 'This folder no longer exists. Refresh the library.';
      const scoped = folderState.folders.filter((folder) => folder.scope === target.scope);
      const current = scoped.findIndex((folder) => folder.id === action.id);
      if (action.index < 0 || action.index >= scoped.length) {{
        throw "Choose a position within this mode's folders.";
      }}
      const [moved] = scoped.splice(current, 1);
      scoped.splice(action.index, 0, moved);
      let cursor = 0;
      folderState.folders = folderState.folders.map((folder) =>
        folder.scope === target.scope ? scoped[cursor++] : folder
      );
    }} else if (action.kind === 'remove') {{
      const index = folderState.folders.findIndex((folder) => folder.id === action.id);
      if (index < 0) throw 'This folder no longer exists. Refresh the library.';
      folderState.folders.splice(index, 1);
    }} else if (action.kind === 'file') {{
      const target = folderState.folders.find((folder) => folder.id === action.id);
      if (!target) throw 'This folder no longer exists. Refresh the library.';
      if (!Array.isArray(action.members) || action.members.length === 0) {{
        throw 'Choose at least one item.';
      }}
      const keys = new Set(action.members.map(memberKey));
      if (keys.size !== action.members.length) {{
        throw 'Choose each item once per change.';
      }}
      for (const member of action.members) {{
        if (
          (target.scope === 'instances' && member.kind !== 'instance') ||
          (target.scope === 'worlds' && member.kind !== 'world')
        ) {{
          throw 'This item belongs to a different library mode.';
        }}
        if (resolveMember(member) !== 'resolved') {{
          throw 'This item is no longer available. Refresh the library before filing it.';
        }}
      }}
      for (const folder of folderState.folders) {{
        if (folder.scope === target.scope) {{
          folder.members = folder.members.filter(
            (member) => !keys.has(memberKey(member))
          );
        }}
      }}
      target.members.push(...clone(action.members));
    }} else if (action.kind === 'unfile') {{
      const target = folderState.folders.find((folder) => folder.id === action.id);
      if (!target) throw 'This folder no longer exists. Refresh the library.';
      if (!Array.isArray(action.members) || action.members.length === 0) {{
        throw 'Choose at least one item.';
      }}
      const keys = new Set(action.members.map(memberKey));
      target.members = target.members.filter(
        (member) => !keys.has(memberKey(member))
      );
    }} else {{
      throw 'Unexpected folder action in fixture: ' + JSON.stringify(action);
    }}
    if (JSON.stringify(folderState.folders) !== before) {{
      folderState.revision = nextRevision();
    }}
  }}

  window.bridgeState = {{
    folderReads: 0,
    folderChanges: [],
    modeWrites: [],
    currentSnapshot: () => snapshot(),
    profilesSnapshot: () => clone(profiles)
  }};

  window.__simulateExternalFolderChange = () => {{
    folderState.revision = cfg.externalRevision;
    folderState.folders.push({{
      id: cfg.externalFolderId,
      scope: 'instances',
      label: 'External',
      members: []
    }});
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
              inventory: {{
                instancePresent: true,
                rows: [{{ label: 'Fixture mod', status: 'Enabled' }}],
                totalCount: 1,
                notes: []
              }}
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
          window.bridgeState.folderReads += 1;
          return snapshot();
        case 'change_library_folders':
          window.bridgeState.folderChanges.push(clone(args));
          if ((args.revision ?? null) !== folderState.revision) {{
            throw cfg.staleError;
          }}
          applyFolderAction(args.action);
          return snapshot();
        case 'read_library_mode':
          return {{ mode: 'worlds', issue: null }};
        case 'set_library_mode':
          window.bridgeState.modeWrites.push(args.mode);
          return args.mode;
        case 'read_world_library':
          return {{ worlds: [clone(world)], issues: [], recommendedKey: world.key }};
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

    # Initial load lands on Worlds; switch to Instances to exercise instance folders.
    expect(page.get_by_role("searchbox", name="Search worlds")).to_be_visible()
    page.get_by_role("button", name="Instances", exact=True).click()
    expect(page.get_by_role("searchbox", name="Search instances")).to_be_visible()
    expect(page.get_by_role("heading", name="Test instance", exact=True)).to_be_visible()

    rail = page.get_by_role("navigation", name="Library", exact=True)
    expect(rail.get_by_role("button", name="Survival", exact=True)).to_be_visible()
    expect(rail.get_by_role("button", name="Creative", exact=True)).to_be_visible()
    expect(rail.get_by_role("button", name="Ungrouped", exact=True)).to_be_visible()
    expect(
        rail.get_by_role("list", name="Survival").get_by_role(
            "button", name=re.compile("^Test instance")
        )
    ).to_be_visible()
    expect(
        rail.get_by_role("list", name="Ungrouped").get_by_role(
            "button", name=re.compile("^Second instance")
        )
    ).to_be_visible()

    profiles_before = page.evaluate("bridgeState.profilesSnapshot()")

    # 1) Open FolderManager via keyboard and verify listbox keyboard focus navigation.
    manager_btn = page.get_by_role("button", name="Manage folders", exact=True)
    expect(manager_btn).to_be_enabled()
    manager_btn.focus()
    manager_btn.press("Enter")

    dialog = page.get_by_role("dialog", name="Library folders · Instances")
    expect(dialog).to_be_visible()

    folder_list = dialog.get_by_role("listbox", name="Folders in Instances", exact=True)
    survival_opt = folder_list.get_by_role("option", name="Survival folder, Instances", exact=True)
    creative_opt = folder_list.get_by_role("option", name="Creative folder, Instances", exact=True)
    expect(survival_opt).to_have_attribute("aria-selected", "true")
    expect(creative_opt).to_have_attribute("aria-selected", "false")

    survival_opt.focus()
    survival_opt.press("ArrowDown")
    expect(creative_opt).to_have_attribute("aria-selected", "true")
    expect(creative_opt).to_be_focused()
    expect(dialog.get_by_text("This folder is empty.", exact=True)).to_be_visible()

    creative_opt.press("Home")
    expect(survival_opt).to_have_attribute("aria-selected", "true")
    expect(survival_opt).to_be_focused()
    expect(
        dialog.get_by_role("region", name="Survival members", exact=True).get_by_text(
            "Test instance", exact=True
        )
    ).to_be_visible()

    survival_opt.press("End")
    expect(creative_opt).to_have_attribute("aria-selected", "true")
    expect(creative_opt).to_be_focused()

    # 2) Create folder: Escape cancels sub-stage & restores focus; Enter submits & focuses new option.
    new_folder_btn = dialog.get_by_role("button", name="New folder", exact=True)
    new_folder_btn.click()

    name_input = dialog.get_by_label("Folder name", exact=True)
    expect(name_input).to_be_visible()
    expect(name_input).to_be_focused()

    page.keyboard.press("Escape")
    expect(dialog).to_be_visible()
    expect(name_input).to_have_count(0)
    expect(new_folder_btn).to_be_focused()

    new_folder_btn.press("Enter")
    expect(name_input).to_be_visible()
    expect(name_input).to_be_focused()
    name_input.fill("Modpacks")
    name_input.press("Enter")

    expect(dialog.get_by_role("status")).to_have_text("Folder created in this mode.")
    modpacks_opt = folder_list.get_by_role("option", name="Modpacks folder, Instances", exact=True)
    expect(modpacks_opt).to_be_visible()
    expect(modpacks_opt).to_have_attribute("aria-selected", "true")
    expect(modpacks_opt).to_be_focused()
    assert page.evaluate("bridgeState.folderChanges")[-1] == {
        "revision": REV_INITIAL,
        "action": {"kind": "create", "scope": "instances", "label": "Modpacks"},
    }

    # 3) Rename folder: Escape restores focus to Rename; rename preserves members and focus.
    modpacks_opt.press("Home")
    expect(survival_opt).to_be_focused()
    expect(survival_opt).to_have_attribute("aria-selected", "true")

    rename_survival_btn = dialog.get_by_role(
        "button", name="Rename Survival folder", exact=True
    )
    rename_survival_btn.click()
    expect(name_input).to_be_focused()
    expect(name_input).to_have_value("Survival")

    page.keyboard.press("Escape")
    expect(dialog).to_be_visible()
    expect(name_input).to_have_count(0)
    expect(rename_survival_btn).to_be_focused()

    rename_survival_btn.press("Enter")
    expect(name_input).to_be_focused()
    expect(name_input).to_have_value("Survival")
    name_input.fill("Adventures")
    name_input.press("Enter")

    expect(dialog.get_by_role("status")).to_have_text(
        "Folder renamed. Its members keep their places."
    )
    adventures_opt = folder_list.get_by_role(
        "option", name="Adventures folder, Instances", exact=True
    )
    expect(adventures_opt).to_be_visible()
    expect(adventures_opt).to_have_attribute("aria-selected", "true")
    rename_adventures_btn = dialog.get_by_role(
        "button", name="Rename Adventures folder", exact=True
    )
    expect(rename_adventures_btn).to_be_focused()
    expect(
        dialog.get_by_role("region", name="Adventures members", exact=True).get_by_text(
            "Test instance", exact=True
        )
    ).to_be_visible()
    assert page.evaluate("bridgeState.folderChanges")[-1] == {
        "revision": REV_SEQUENCE[0],
        "action": {"kind": "rename", "id": SURVIVAL_ID, "label": "Adventures"},
    }

    # 4) Membership picker: keyboard focus, Escape cancel, filing + moving item out of previous folder.
    modpacks_opt.click()
    expect(modpacks_opt).to_have_attribute("aria-selected", "true")

    file_items_btn = dialog.get_by_role(
        "button", name="File items in this folder", exact=True
    )
    file_items_btn.click()

    picker_group = dialog.get_by_role(
        "group", name="Items to file into Modpacks", exact=True
    )
    expect(picker_group).to_be_visible()
    first_pick = picker_group.get_by_role(
        "checkbox", name="Test instance, Adventures", exact=True
    )
    second_pick = picker_group.get_by_role(
        "checkbox", name="Second instance, Ungrouped", exact=True
    )
    expect(first_pick).to_be_enabled()
    expect(second_pick).to_be_enabled()
    expect(first_pick).to_be_focused()

    page.keyboard.press("Escape")
    expect(dialog).to_be_visible()
    expect(picker_group).to_have_count(0)
    expect(file_items_btn).to_be_focused()

    file_items_btn.press("Enter")
    expect(first_pick).to_be_focused()
    first_pick.press("Space")
    expect(first_pick).to_be_checked()
    second_pick.check()
    expect(second_pick).to_be_checked()

    dialog.get_by_role(
        "button", name="File selected items in this folder", exact=True
    ).click()

    expect(dialog.get_by_role("status")).to_have_text(
        "Selected items filed in this folder."
    )
    expect(file_items_btn).to_be_focused()
    modpacks_members = dialog.get_by_role(
        "region", name="Modpacks members", exact=True
    )
    expect(modpacks_members.get_by_text("2 members", exact=True)).to_be_visible()
    expect(modpacks_members.get_by_text("Test instance", exact=True)).to_be_visible()
    expect(modpacks_members.get_by_text("Second instance", exact=True)).to_be_visible()
    assert page.evaluate("bridgeState.folderChanges")[-1] == {
        "revision": REV_SEQUENCE[1],
        "action": {
            "kind": "file",
            "id": MODPACKS_ID,
            "members": [
                {"kind": "instance", "id": PROFILE_1_ID},
                {"kind": "instance", "id": PROFILE_2_ID},
            ],
        },
    }

    # Reopen picker when all items are already filed: checkboxes disabled, focus falls back to Cancel.
    file_items_btn.click()
    expect(
        picker_group.get_by_role(
            "checkbox", name="Test instance, Modpacks, already in this folder", exact=True
        )
    ).to_be_disabled()
    expect(
        picker_group.get_by_role(
            "checkbox",
            name="Second instance, Modpacks, already in this folder",
            exact=True,
        )
    ).to_be_disabled()
    cancel_picker_btn = dialog.get_by_role(
        "button", name="Cancel filing items", exact=True
    )
    expect(cancel_picker_btn).to_be_focused()
    cancel_picker_btn.press("Escape")
    expect(file_items_btn).to_be_focused()

    # Confirm Test instance moved out of Adventures when filed into Modpacks.
    adventures_opt.click()
    expect(
        dialog.get_by_role("region", name="Adventures members", exact=True).get_by_text(
            "This folder is empty.", exact=True
        )
    ).to_be_visible()

    # 5) Stale revision reload: reject without silent replay, reload latest snapshot, explicit retry succeeds.
    new_folder_btn.click()
    expect(name_input).to_be_focused()
    name_input.fill("Stale Retry")

    reads_before_stale = page.evaluate("bridgeState.folderReads")
    changes_before_stale = len(page.evaluate("bridgeState.folderChanges"))
    page.evaluate("window.__simulateExternalFolderChange()")
    name_input.press("Enter")

    alert = dialog.get_by_role("alert")
    expect(alert).to_be_visible()
    expect(alert).to_contain_text(STALE_FOLDER_ERROR)
    reload_btn = alert.get_by_role("button", name="Reload folders", exact=True)
    expect(reload_btn).to_be_visible()
    expect(name_input).to_have_value("Stale Retry")

    # Verify automatic reload happened once and rejected write was NOT replayed.
    page.wait_for_function(
        "(expected) => window.bridgeState.folderReads === expected",
        arg=reads_before_stale + 1,
    )
    assert len(page.evaluate("bridgeState.folderChanges")) == changes_before_stale + 1
    assert page.evaluate("bridgeState.folderChanges")[-1] == {
        "revision": REV_SEQUENCE[2],
        "action": {"kind": "create", "scope": "instances", "label": "Stale Retry"},
    }
    snapshot_after_stale = page.evaluate("bridgeState.currentSnapshot()")
    assert [f["label"] for f in snapshot_after_stale["folders"]] == [
        "Adventures",
        "Creative",
        "Modpacks",
        "External",
    ]

    # Manual Reload folders button clears alert and keeps draft ready for explicit retry.
    reload_btn.click()
    expect(alert).to_have_count(0)
    page.wait_for_function(
        "(expected) => window.bridgeState.folderReads === expected",
        arg=reads_before_stale + 2,
    )
    expect(name_input).to_have_value("Stale Retry")

    dialog.get_by_role("button", name="Create folder", exact=True).click()
    expect(dialog.get_by_role("status")).to_have_text("Folder created in this mode.")
    external_opt = folder_list.get_by_role(
        "option", name="External folder, Instances", exact=True
    )
    retry_opt = folder_list.get_by_role(
        "option", name="Stale Retry folder, Instances", exact=True
    )
    expect(external_opt).to_be_visible()
    expect(retry_opt).to_be_visible()
    expect(retry_opt).to_have_attribute("aria-selected", "true")
    expect(retry_opt).to_be_focused()
    assert page.evaluate("bridgeState.folderChanges")[-1] == {
        "revision": REV_EXTERNAL,
        "action": {"kind": "create", "scope": "instances", "label": "Stale Retry"},
    }

    # 6) Delete folder preserving members, verify focus moves to fallback option, then Escape closes cleanly.
    modpacks_opt.click()
    expect(modpacks_opt).to_have_attribute("aria-selected", "true")
    expect(modpacks_members.get_by_text("2 members", exact=True)).to_be_visible()

    dialog.get_by_role("button", name="Remove Modpacks folder", exact=True).click()
    expect(dialog.get_by_role("status")).to_have_text(
        "Folder removed. Its members returned to Ungrouped."
    )
    expect(modpacks_opt).to_have_count(0)
    expect(external_opt).to_have_attribute("aria-selected", "true")
    expect(external_opt).to_be_focused()
    assert page.evaluate("bridgeState.folderChanges")[-1] == {
        "revision": REV_SEQUENCE[3],
        "action": {"kind": "remove", "id": MODPACKS_ID},
    }

    # Close dialog via Escape: restores focus to Manage folders and keeps Instances mode.
    page.keyboard.press("Escape")
    expect(dialog).to_be_hidden()
    expect(manager_btn).to_be_focused()
    expect(page.get_by_role("searchbox", name="Search instances")).to_be_visible()

    # Verify deleted folder is gone from the rail while both members are preserved under Ungrouped.
    expect(rail.get_by_role("button", name="Modpacks", exact=True)).to_have_count(0)
    expect(rail.get_by_role("button", name="Adventures", exact=True)).to_be_visible()
    expect(rail.get_by_role("button", name="External", exact=True)).to_be_visible()
    expect(rail.get_by_role("button", name="Stale Retry", exact=True)).to_be_visible()

    ungrouped_list = rail.get_by_role("list", name="Ungrouped")
    preserved_first = ungrouped_list.get_by_role(
        "button", name=re.compile("^Test instance")
    )
    preserved_second = ungrouped_list.get_by_role(
        "button", name=re.compile("^Second instance")
    )
    expect(preserved_first).to_be_visible()
    expect(preserved_second).to_be_visible()

    preserved_second.click()
    expect(
        page.get_by_role("heading", name="Second instance", exact=True)
    ).to_be_visible()
    assert page.evaluate("bridgeState.profilesSnapshot()") == profiles_before

    assert not errors, errors
    assert not page.locator("video,audio").count()
    assert not [url for url in requests if not url.startswith(origin)], requests


if __name__ == "__main__":
    directory = Path(__file__).resolve().parents[1] / "dist"
    if not (directory / "index.html").is_file():
        raise SystemExit(
            "dist/index.html missing; build the frontend before running this check"
        )
    with ThreadingHTTPServer(
        ("127.0.0.1", 0), partial(Quiet, directory=directory)
    ) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with sync_playwright() as pw:
                browser = pw.chromium.launch()
                page = browser.new_page(viewport=dict(width=1040, height=760))
                page.set_default_timeout(6000)
                verify(page, f"http://127.0.0.1:{server.server_port}/")
                print("Folder management dialog checks passed")
                browser.close()
        finally:
            server.shutdown()
