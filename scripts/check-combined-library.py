"""Exercise the built renderer with synthetic profiles, destinations and no network."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
import re

from playwright.sync_api import expect, sync_playwright

BRIDGE = """
const id = '0ddfed53-76d4-47f4-ab31-8cd392aa4a03';
const profile = { id, name:'Test instance', version:'1.21.1', memoryMiB:2048,
                  windowWidth:1280, windowHeight:720 };
const world = { key:id+':sample', id:{instance:id,directory:'sample'}, displayName:'Sample world',
                backing:'local', instanceName:profile.name, version:profile.version, loader:null,
                selected:true, issue:null, launch:'unavailable' };
window.writes = [];
window.__TAURI_INTERNALS__ = {
  transformCallback:()=>1,
  async invoke(cmd,args) {
    switch(cmd) {
      case 'plugin:event|listen': return 1;
      case 'apply_desktop_theme': return;
      case 'minecraft_account_status': return 'unsupported';
      case 'personal_library': return [profile];
      case 'open_library': return {state:'ready'};
        case 'is_comparison_review': return false;
      case 'read_screenshot_summary': return {listed:0,incomplete:false,rows:[]};
      case 'read_profile_icon': return null;
      case 'read_server_binding': return {profileId:args.profileId,serverAddress:null,packSummary:null,readiness:'noServer',readinessMessage:'No saved address.'};
      case 'read_instance_content': return {profileId:args.profileId,mods:{status:'ready',inventory:{instancePresent:true,rows:[{label:'Fixture mod',status:'Enabled'}],totalCount:1,notes:[]}},packs:{status:'ready',inventory:{gameRoot:'present',folders:[]}}};
      case 'read_home_order': return {pinned:[],recent:[]};
      case 'set_instance_pin':
        if (args.profileId !== id || typeof args.pinned !== 'boolean') throw 'Invalid pin';
        return {pinned:args.pinned?[id]:[],recent:[]};
      case 'touch_recent_instance': return {pinned:[],recent:[]};
      case 'read_library_folders': return {revision:id, folders:[
        {id:'2f7e7526-f5b7-4a73-9286-7a20d70dddf6',scope:'instances',label:'Survival',
         members:[{member:{kind:'instance',id},resolution:'resolved'}]},
        {id:'36ef155f-87b6-448b-8213-d8cf0161d8ab',scope:'instances',label:'Creative',members:[]}
      ]};
      case 'read_library_mode': return {mode:'worlds',issue:null};
      case 'set_library_mode': window.writes.push(args.mode); return args.mode;
      case 'read_world_library': return {worlds:[world],issues:[],recommendedKey:world.key};
      case 'read_instance_targets': return {profileId:id,revision:null,worlds:[],
        destinations:[],selected:null,worldIssue:null,missingLabels:[]};
      case 'read_world_preview': return {profileId:id,visit:null,statusMessage:'No verified visit'};
      default: throw Error('Unavailable in renderer fixture: '+cmd);
    }
  }
};
"""


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def verify_instance_form(page, origin):
    page.add_init_script(BRIDGE.replace("switch(cmd) {", """
      switch(cmd) {
        case 'edit_profile_dialog':
          if (!args.submission) return {prompt: {
            title:'New vanilla instance', accept:'Create instance', revision:'fixture',
            name:'', version:'26.3', versions:['26.3','1.21.1'],
            numbers:['2048','1280','720'],lockedVersion:false
          }};
          if (args.submission.name === 'Rejected name') return {validation:'Choose another name'};
          if (args.submission.name === 'Slow save') {
            return new Promise(resolve => {
              window.finishSlowSave = () => resolve({validation:'Try again'});
            });
          }
          window.submitted = args.submission;
          return { profiles:[profile], selectedId:id };
    """))
    page.goto(origin)
    # Compact Escape regression: open detail view with history and an active search query.
    page.get_by_role('button', name='Instances', exact=True).click()
    search = page.get_by_role('searchbox', name='Search instances')
    search.fill('Test')
    page.get_by_role('list', name='Results').get_by_role('button', name=re.compile('^Test instance')).click()
    library = page.locator('.carbon-library')
    heading = page.get_by_role('heading', name='Test instance', exact=True)
    go_back = page.get_by_role('button', name='Go back')
    expect(library).to_have_class(re.compile(r'\bdetail-open\b'))
    expect(heading).to_be_visible()
    expect(go_back).to_be_visible()

    opener = page.locator('.carbon-shell-titlebar .new-btn')
    opener.click()
    dialog = page.get_by_role('dialog', name='New vanilla instance')
    expect(dialog).to_be_visible()
    page.keyboard.press('Escape')
    expect(dialog).to_have_count(0)
    expect(opener).to_be_focused()
    assert not page.evaluate('window.submitted')
    expect(library).to_have_class(re.compile(r'\bdetail-open\b'))
    expect(heading).to_be_visible()
    expect(go_back).to_be_visible()

    # Escape while saving neither closes the dialog nor navigates compact Library.
    opener.click()
    expect(dialog).to_be_visible()
    dialog.get_by_label('Instance name').fill('Slow save')
    dialog.get_by_role('button', name='Create instance').click()
    page.wait_for_function('typeof window.finishSlowSave === "function"')
    page.keyboard.press('Escape')
    expect(dialog).to_be_visible()
    expect(library).to_have_class(re.compile(r'\bdetail-open\b'))
    page.evaluate('window.finishSlowSave()')
    expect(dialog.get_by_role('alert')).to_have_text('Try again')
    page.keyboard.press('Escape')
    expect(dialog).to_have_count(0)
    expect(library).to_have_class(re.compile(r'\bdetail-open\b'))
    expect(go_back).to_be_visible()

    # Compact Escape outside the modal still navigates back to the list and preserves search.
    page.keyboard.press('Escape')
    expect(library).not_to_have_class(re.compile(r'\bdetail-open\b'))
    expect(search).to_have_value('Test')

    # Re-open on compact for constraint, draft-preservation, and Unicode scalar tests.
    opener.click()
    name_field = dialog.get_by_label('Instance name')
    expect(name_field).not_to_have_attribute('maxlength', re.compile('.*'))
    name_field.fill('Test instance')
    dialog.get_by_label('Minecraft version').select_option(label='1.21.1')
    dialog.get_by_label('Maximum memory').fill('128')
    dialog.get_by_role('button', name='Create instance').click()
    expect(dialog).to_be_visible()
    assert not page.evaluate('window.submitted')
    dialog.get_by_label('Maximum memory').fill('4096')
    name_field.fill('Rejected name')
    dialog.get_by_role('button', name='Create instance').click()
    expect(dialog.get_by_role('alert')).to_have_text('Choose another name')
    expect(dialog.get_by_label('Maximum memory')).to_have_value('4096')
    expect(name_field).to_have_value('Rejected name')

    # Unicode scalar limit: 81 BMP or astral characters fail; 80 astral (160 UTF-16 units) succeed.
    eighty_astral = '😀' * 80
    eighty_one_astral = '😀' * 81
    name_field.fill('日' * 81)
    assert name_field.evaluate('el => el.validity.valid') is False
    assert name_field.evaluate('el => el.validationMessage') == 'Use a profile name of 1 to 80 characters.'
    dialog.get_by_role('button', name='Create instance').click()
    expect(dialog).to_be_visible()
    assert not page.evaluate('window.submitted')

    name_field.fill(eighty_one_astral)
    expect(name_field).to_have_value(eighty_one_astral)
    assert name_field.evaluate('el => el.validity.valid') is False
    assert name_field.evaluate('el => el.validationMessage') == 'Use a profile name of 1 to 80 characters.'
    dialog.get_by_role('button', name='Create instance').click()
    expect(dialog).to_be_visible()
    assert not page.evaluate('window.submitted')

    name_field.fill(f'  {eighty_astral}  ')
    assert name_field.evaluate('el => el.validity.valid') is True
    dialog.get_by_role('button', name='Create instance').click()
    expect(dialog).to_have_count(0)
    assert page.evaluate('window.submitted') == dict(
        name=eighty_astral, version='1.21.1', numbers=['4096', '1280', '720'], revision='fixture')

    # Wide viewport Escape regression: modal Escape does not clear search or pop history.
    page.evaluate('window.submitted = null')
    page.set_viewport_size(dict(width=1040, height=760))
    search.fill('Test')
    expect(search).to_have_value('Test')
    expect(go_back).to_be_visible()
    opener.click()
    expect(dialog).to_be_visible()
    page.keyboard.press('Escape')
    expect(dialog).to_have_count(0)
    expect(opener).to_be_focused()
    expect(search).to_have_value('Test')
    expect(go_back).to_be_visible()
    assert not page.evaluate('window.submitted')

    # Standard submit path still succeeds.
    opener.click()
    dialog.get_by_label('Instance name').fill('Test instance')
    dialog.get_by_label('Minecraft version').select_option(label='1.21.1')
    dialog.get_by_label('Maximum memory').fill('4096')
    dialog.get_by_role('button', name='Create instance').click()
    expect(dialog).to_have_count(0)
    assert page.evaluate('window.submitted') == dict(
        name='Test instance', version='1.21.1', numbers=['4096', '1280', '720'], revision='fixture')


def verify(page, origin):
    requests = []
    errors = []
    page.on("request", lambda req: requests.append(req.url))
    page.on("pageerror", lambda exc: errors.append(str(exc)))
    page.add_init_script(BRIDGE)
    page.goto(origin)
    expect(page.get_by_role("searchbox", name="Search worlds")).to_be_visible()
    expect(page.get_by_role("list", name="All worlds").get_by_role("button", name=re.compile("^Sample world"))).to_be_visible()
    assert page.evaluate("writes") == []
    page.get_by_role("button", name="Instances", exact=True).click()
    expect(page.get_by_role("searchbox", name="Search instances")).to_be_visible()
    expect(page.get_by_role("heading", name="Test instance", exact=True)).to_be_visible()
    assert page.evaluate("writes") == ["instances"]
    rail = page.get_by_role("navigation", name="Library", exact=True)
    folder = rail.get_by_role("button", name="Survival", exact=True)
    entry = rail.locator(".rail-entry")
    expect(folder).to_have_attribute("aria-expanded", "true")
    expect(entry).to_be_visible()
    folder.press("ArrowLeft")
    expect(entry).to_be_hidden()
    folder.press("End")
    expect(rail.get_by_role("button", name="Creative", exact=True)).to_be_focused()
    page.keyboard.press("Home")
    expect(folder).to_be_focused()
    search = page.get_by_role("searchbox", name="Search instances")
    search.fill("Test")
    expect(entry).to_be_visible()
    search.press("Escape")
    expect(entry).to_be_hidden()
    folder.press("ArrowRight")
    expect(entry).to_be_visible()
    folder.press("Space")
    expect(entry).to_be_hidden()
    folder.press("Enter")
    expect(entry).to_be_visible()
    manager = page.get_by_role("button", name="Manage folders", exact=True)
    manager.click()
    expect(page.get_by_role("dialog")).to_be_visible()
    page.keyboard.press("Escape")
    expect(manager).to_be_focused()
    page.get_by_role("button", name="Pin Test instance", exact=True).click()
    page.get_by_role("button", name="Unpin Test instance", exact=True).click()
    expect(page.get_by_role("button", name="Pin Test instance", exact=True)).to_be_visible()
    actions = page.get_by_role("button", name="Actions for Test instance", exact=True)
    actions.click()
    expect(page.get_by_role("menu")).to_be_visible()
    page.keyboard.press("Escape")
    expect(actions).to_be_focused()
    picker = page.get_by_role("button", name=re.compile("Choose scenery"))
    expect(picker).to_have_accessible_name("Choose scenery (Tuscany Villas)")
    assert len([url for url in requests if url.endswith(".webp")]) == 1
    picker.click()
    page.get_by_text("Cherry Blossom Avenue", exact=True).click()
    expect(picker).to_have_accessible_name("Choose scenery (Cherry Blossom Avenue)")
    picker.click()
    page.get_by_text("Neutral backdrop", exact=True).click()
    expect(picker).to_have_accessible_name("Choose scenery (Neutral backdrop)")
    for width in (1280, 1040, 960, 780, 737, 736, 735, 390):
        page.set_viewport_size(dict(width=width, height=640))
        page.wait_for_function("document.documentElement.scrollWidth === innerWidth")
    assert not errors, errors
    assert not page.locator("video,audio").count()
    assert not [url for url in requests if not url.startswith(origin)], requests


if __name__ == "__main__":
    directory = Path(__file__).resolve().parents[1] / "dist"
    with ThreadingHTTPServer(("127.0.0.1", 0), partial(Quiet, directory=directory)) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with sync_playwright() as pw:
                browser = pw.chromium.launch()
                page = browser.new_page(viewport=dict(width=1040, height=760))
                page.set_default_timeout(6000)
                verify(page, f"http://127.0.0.1:{server.server_port}/")
                print("Worlds, Instances, scenery and reflow checks passed")
                form = browser.new_page(viewport=dict(width=390, height=640))
                form.set_default_timeout(6000)
                verify_instance_form(form, f"http://127.0.0.1:{server.server_port}/")
                print("In-window instance editor cancel, validation and submit passed")
                browser.close()
        finally:
            server.shutdown()
