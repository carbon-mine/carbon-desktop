"""Exercise the account toolbar and Play requirements in the built Svelte renderer."""
import argparse
import json
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import expect, sync_playwright


BRIDGE = r"""
(status, afterDialog = status) => {
  const profile = {id: '0ddfed53-76d4-47f4-ab31-8cd392aa4a03', name: 'Test instance',
    version: '26.3', memoryMiB: 2048, windowWidth: 1280, windowHeight: 720};
  window.accountDialogCalls = 0;
  window.accountReads = 0;
  window.__TAURI_INTERNALS__ = {
    transformCallback() { return 1; },
    async invoke(command, args) {
      switch (command) {
        case 'open_library': return {state:'ready'};
        case 'is_comparison_review': return true;
        case 'read_screenshot_summary': return {listed:0,incomplete:false,rows:[]};
        case 'read_profile_icon': return null;
        case 'read_server_binding': return {profileId:args.profileId,serverAddress:null,packSummary:null,readiness:'noServer',readinessMessage:'No saved address.'};
        case 'read_instance_content': return {profileId:args.profileId,mods:{status:'ready',inventory:{instancePresent:true,rows:[{label:'Fixture mod',status:'Enabled'}],totalCount:1,notes:[]}},packs:{status:'ready',inventory:{gameRoot:'present',folders:[]}}};
        case 'read_home_order': return {pinned:[],recent:[]};
        case 'set_instance_pin': return {pinned:[],recent:[]};
        case 'touch_recent_instance': return {pinned:[],recent:[]};
        case 'read_library_folders': return {revision:null,folders:[]};
        case 'read_library_mode': return {mode:'instances', issue:null};
        case 'personal_library': return [profile];
        case 'minecraft_account_status':
          window.accountReads += 1;
          return status;
        case 'show_minecraft_accounts':
          window.accountDialogCalls += 1;
          if (afterDialog !== status) {
            await new Promise(resolve => { window.finishAccountDialog = resolve; });
          }
          status = afterDialog;
          return;
        default: throw new Error('Unhandled in account renderer test: ' + command);
      }
    }
  };
}
"""


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def verify(browser, address, status, label, explanation, *, after_dialog=None):
    page = browser.new_page(viewport={"width": 1040, "height": 760})
    try:
        if after_dialog:
            # Only an explicit refresh on dialog return can satisfy this case.
            page.add_init_script("window.setInterval = () => 0")
        page.add_init_script(f"({BRIDGE})({json.dumps(status)}, {json.dumps(after_dialog or status)})")
        page.goto(address)
        toolbar = page.get_by_role("button", name=label, exact=True)
        expect(toolbar).to_be_visible()
        if status == "unsupported":
            expect(toolbar).to_be_disabled()
            assert page.evaluate("window.accountDialogCalls") == 0
        else:
            toolbar.click()
            page.wait_for_function("window.accountDialogCalls === 1")
            if after_dialog:
                search = page.get_by_role("searchbox", name="Search instances")
                search.focus()
                expect(search).to_be_focused()
                reads = page.evaluate("window.accountReads")
                page.evaluate("window.finishAccountDialog()")
                page.wait_for_function("before => window.accountReads > before", arg=reads)
            returned_label = "Minecraft account" if after_dialog == "verified" else label
            expect(page.get_by_role("button", name=returned_label, exact=True)).to_be_focused()
        if status in ("unsupported", "unavailable"):
            expect(page.get_by_role("button", name="Sign in with Microsoft", exact=True)).to_have_count(0)
        page.get_by_role("button", name="Play", exact=True).click()
        expect(page.get_by_role("heading", name="Play requirements")).to_be_focused()
        expect(page.get_by_text(explanation, exact=True)).to_be_visible()
        expect(page.get_by_text("Protected Minecraft launch is still in development.", exact=True)).to_be_visible()
    finally:
        page.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", help="Installed Chromium browser channel, for example msedge")
    args = parser.parse_args()
    dist = Path(__file__).resolve().parents[1] / "dist"
    if not (dist / "index.html").is_file():
        parser.error("run bun run build first")
    handler = partial(QuietHandler, directory=dist)
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            address = f"http://127.0.0.1:{server.server_port}/"
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(channel=args.channel)
                verify(browser, address, "unavailable", "Microsoft account",
                       "Microsoft sign-in is unavailable. Open Microsoft account for details.")
                verify(browser, address, "unsupported", "Microsoft account",
                       "Minecraft account controls are unavailable on this platform.")
                verify(browser, address, "signIn", "Sign in with Microsoft",
                       "Verify your Minecraft account to check Java Edition entitlement.")
                verify(browser, address, "available", "Minecraft account",
                       "Verify your Minecraft account to check Java Edition entitlement.")
                verify(browser, address, "verified", "Minecraft account", "Microsoft account verified.")
                verify(browser, address, "signIn", "Sign in with Microsoft",
                       "Microsoft account verified.", after_dialog="verified")
                browser.close()
        finally:
            server.shutdown()
    print("Account renderer checks passed")


if __name__ == "__main__":
    main()
