"""Synthetic startup contract. No native roots are accessed by this renderer test."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import expect, sync_playwright

BRIDGE = """
window.calls = [];
window.__TAURI_INTERNALS__ = {
  async invoke(name,args) {
    window.calls.push(name);
    if (window.cancelled && name === 'open_library') {
      if (args.requestId !== 'original') throw 'Lost operation ID';
      return {state:'interrupted',message:'Copy cancelled after reload.'};
    }
    if (sessionStorage.busy) {
      if (name === 'open_library') return {state:'working',id:'original',cancellable:true};
      if (name === 'cancel_library_copy' && args.requestId === 'original') {
        sessionStorage.removeItem('busy');
        window.cancelled=true;
        return;
      }
      throw 'Stale operation';
    }
    if (name === 'open_library') return {state:'choice'};
    if (name === 'review_library_copy') {
      if (window.failure) throw 'Cannot inspect this library.';
      return {state:'preview',profiles:2,files:17,required:10485760,available:window.low?0:20971520,
        excluded:2,warnings:0,sufficient:!window.low};
    }
    if (name === 'confirm_library_copy') {
      return new Promise((_,reject)=> { window.cancel = ()=>reject('Copy cancelled.'); });
    }
    if (name === 'cancel_library_copy') return window.cancel();
    if (name === 'start_fresh_library') throw 'A destination appeared. No files were replaced.';
    throw 'Unexpected service request: '+name;
  }
};
"""


def exercise(page, url):
    page.add_init_script(BRIDGE)
    page.goto(url)
    def button(name):
        return page.get_by_role("button", name=name, exact=True)
    expect(button("Review copy")).to_be_visible()
    assert page.evaluate("calls") == ["open_library"]
    page.evaluate("window.low=true")
    button("Review copy").click()
    expect(button("Copy library")).to_be_disabled()
    button("Back").click()
    page.evaluate("window.low=false")
    button("Review copy").click()
    expect(page.get_by_text("2 profiles", exact=False)).to_be_visible()
    assert page.evaluate("calls") == ["open_library","review_library_copy","review_library_copy"]
    button("Copy library").click()
    button("Cancel").click()
    expect(page.get_by_role("alert")).to_contain_text("Copy cancelled")
    page.evaluate("window.failure=true")
    button("Review copy").click()
    expect(page.get_by_role("alert")).to_contain_text("Cannot inspect")
    button("Start fresh…").click()
    assert "start_fresh_library" not in page.evaluate("calls")
    button("Create empty library").click()
    expect(page.get_by_role("alert")).to_contain_text("No files were replaced")
    assert page.evaluate("calls")[-4:] == [
        "confirm_library_copy","cancel_library_copy","review_library_copy","start_fresh_library"
    ]
    page.evaluate("sessionStorage.busy='1'")
    page.reload()
    expect(page.get_by_text("Library operation in progress")).to_be_visible()
    button("Cancel").click()
    expect(page.get_by_role("alert")).to_contain_text("Copy cancelled after reload")
    expect(button("Review copy")).to_be_visible()


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1] / "dist"
    with ThreadingHTTPServer(("127.0.0.1", 0), partial(SimpleHTTPRequestHandler, directory=root)) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with sync_playwright() as pw:
                browser = pw.chromium.launch()
                page = browser.new_page(viewport={"width":390,"height":620})
                page.set_default_timeout(6000)
                exercise(page, f"http://127.0.0.1:{server.server_port}/")
                print("First-run renderer checks passed", flush=True)
                browser.close()
        finally:
            server.shutdown()
