"""Audit built Tauri/Svelte dist accessibility via check-combined-library.py BRIDGE."""
import argparse
import importlib.util
import re
import sys
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from playwright.sync_api import expect, sync_playwright


class QuietHandler(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def load_combined_library_bridge(scripts_dir: Path) -> str:
    source = scripts_dir / "check-combined-library.py"
    if not source.is_file():
        raise FileNotFoundError(f"Missing synthetic bridge module: {source}")
    spec = importlib.util.spec_from_file_location("check_combined_library_bridge", source)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Could not load spec from {source}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    bridge = getattr(module, "BRIDGE", None)
    if not isinstance(bridge, str) or not bridge.strip():
        raise RuntimeError(f"BRIDGE string not found in {source}")
    return bridge


class AuditReport:
    def __init__(self) -> None:
        self.passed: list[tuple[str, str]] = []
        self.failed: list[tuple[str, str]] = []

    def ok(self, name: str, detail: str) -> None:
        self.passed.append((name, detail))
        print(f"[PASS] {name}: {detail}")

    def fail(self, name: str, detail: str) -> None:
        self.failed.append((name, detail))
        print(f"[FAIL] {name}: {detail}")

    def run(self, name: str, fn) -> None:
        try:
            detail = fn()
        except Exception as exc:
            self.fail(name, str(exc))
        else:
            self.ok(name, detail or "ok")


def attach_hygiene(page, origin: str, errors: list[str], external_requests: list[str]) -> None:
    page.on("pageerror", lambda exc: errors.append(str(exc)))
    page.on(
        "request",
        lambda req: external_requests.append(req.url)
        if not req.url.startswith(origin) and not req.url.startswith("data:")
        else None,
    )


def active_element_info(page) -> dict:
    return page.evaluate(
        """() => {
            const el = document.activeElement;
            if (!el) return { tag: null, id: '', role: null, ariaLabel: null, text: '', cls: '', inDialog: false };
            return {
                tag: el.tagName,
                id: el.id || '',
                role: el.getAttribute('role'),
                ariaLabel: el.getAttribute('aria-label'),
                text: (el.innerText || '').trim().replace(/\\s+/g, ' ').slice(0, 60),
                cls: String(el.className || ''),
                inDialog: !!el.closest('[role="dialog"]'),
            };
        }"""
    )


def focus_key(info: dict) -> tuple:
    return (info["tag"], info["id"], info["role"], info["ariaLabel"], info["text"])


def check_shift_f10(
    browser, origin: str, bridge: str, report: AuditReport, errors: list[str], external: list[str]
) -> None:
    def _worlds():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            world_entry = p.locator(".rail-entry").first
            expect(world_entry).to_be_visible()
            world_entry.focus()
            expect(world_entry).to_be_focused()
            p.keyboard.press("Shift+F10")
            menu = p.get_by_role("menu")
            expect(menu).to_be_visible()
            expect(menu.get_by_role("menuitem", name=re.compile(r"Pin Sample world"))).to_be_visible()
            expect(menu.get_by_role("menuitem", name=re.compile(r"Open Test instance"))).to_be_visible()
            expect(menu.get_by_role("menuitem", name=re.compile(r"Open game folder"))).to_be_visible()
            p.keyboard.press("ArrowDown")
            expect(menu.locator("[data-highlighted]")).to_have_count(1)
            p.keyboard.press("Escape")
            expect(menu).to_have_count(0)
            expect(world_entry).to_be_focused()
            return "Worlds rail entry Shift+F10 opened context menu, ArrowDown highlighted item, Escape restored focus"
        finally:
            ctx.close()

    def _instances():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            p.get_by_role("button", name="Instances", exact=True).click()
            expect(p.get_by_role("searchbox", name="Search instances")).to_be_visible()
            inst_entry = p.locator(".rail-entry").first
            expect(inst_entry).to_be_visible()
            inst_entry.focus()
            expect(inst_entry).to_be_focused()
            p.keyboard.press("Shift+F10")
            menu = p.get_by_role("menu")
            expect(menu).to_be_visible()
            expect(menu.get_by_role("menuitem", name=re.compile(r"Pin Test instance"))).to_be_visible()
            expect(menu.get_by_role("menuitem", name=re.compile(r"Edit profile"))).to_be_visible()
            expect(menu.get_by_role("menuitem", name=re.compile(r"Clone profile"))).to_be_visible()
            expect(menu.get_by_role("menuitem", name=re.compile(r"Open game folder"))).to_be_visible()
            p.keyboard.press("ArrowDown")
            expect(menu.locator("[data-highlighted]")).to_have_count(1)
            p.keyboard.press("Escape")
            expect(menu).to_have_count(0)
            expect(inst_entry).to_be_focused()
            return "Instances rail entry Shift+F10 opened context menu, ArrowDown highlighted item, Escape restored focus"
        finally:
            ctx.close()

    report.run("keyboard.shift_f10.worlds", _worlds)
    report.run("keyboard.shift_f10.instances", _instances)


def check_tab_and_reverse_tab(
    browser, origin: str, bridge: str, report: AuditReport, errors: list[str], external: list[str]
) -> None:
    def _full_cycle():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            forward: list[dict] = []
            seen_keys: set[tuple] = set()
            for _ in range(60):
                p.keyboard.press("Tab")
                info = active_element_info(p)
                if info["tag"] == "BODY":
                    if forward:
                        break
                    continue
                key = focus_key(info)
                assert key not in seen_keys, f"Unexpected Tab loop before reaching document end at {info}"
                seen_keys.add(key)
                forward.append(info)
            else:
                raise AssertionError("Forward Tab did not finish document traversal within 60 steps")

            labels = [
                (item["ariaLabel"] or item["text"] or item["id"] or item["tag"])
                for item in forward
            ]
            required_markers = [
                "New instance",
                "Worlds",
                "Instances",
                "Search worlds",
                "Manage folders",
                "Sample world",
                "Library width",
                "Play",
                "Actions for Sample world",
                "Choose scenery",
                "Overview",
                "Instance settings",
            ]
            for marker in required_markers:
                assert any(marker in lbl for lbl in labels), f"Forward Tab skipped '{marker}'; order={labels}"

            # Roving tabindex: unselected tabs (Content, Settings) must not appear in Tab order.
            tab_stops = [item for item in forward if item["role"] == "tab"]
            assert len(tab_stops) == 1 and tab_stops[0]["text"] == "Overview", f"Expected single roving tab stop, got {tab_stops}"

            # Walk backward with Shift+Tab from BODY and verify exact reverse symmetry.
            reverse: list[dict] = []
            for _ in range(len(forward)):
                p.keyboard.press("Shift+Tab")
                info = active_element_info(p)
                assert info["tag"] != "BODY", f"Reverse Tab hit BODY early after {len(reverse)}/{len(forward)} stops"
                reverse.append(info)

            fwd_keys = [focus_key(x) for x in forward]
            rev_keys = [focus_key(x) for x in reversed(reverse)]
            assert fwd_keys == rev_keys, f"Reverse Tab order diverged from forward Tab order: fwd={labels}"
            return f"{len(forward)} tab stops verified forward and exact reverse with Shift+Tab"
        finally:
            ctx.close()

    def _tablist_and_splitter_keys():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            overview = p.get_by_role("tab", name="Overview", exact=True)
            content = p.get_by_role("tab", name="Content", exact=True)
            settings = p.get_by_role("tab", name="Settings", exact=True)
            overview.focus()
            overview.press("ArrowRight")
            expect(content).to_be_focused()
            expect(content).to_have_attribute("aria-selected", "true")
            content.press("End")
            expect(settings).to_be_focused()
            expect(settings).to_have_attribute("aria-selected", "true")
            settings.press("Home")
            expect(overview).to_be_focused()
            expect(overview).to_have_attribute("aria-selected", "true")

            splitter = p.get_by_role("separator", name="Library width", exact=True)
            splitter.focus()
            expect(splitter).to_have_attribute("aria-valuenow", "254")
            splitter.press("Home")
            expect(splitter).to_have_attribute("aria-valuenow", "190")
            splitter.press("End")
            expect(splitter).to_have_attribute("aria-valuenow", "290")
            splitter.press("Enter")
            expect(splitter).to_have_attribute("aria-valuenow", "254")
            splitter.press("Shift+ArrowLeft")
            expect(splitter).to_have_attribute("aria-valuenow", "234")
            splitter.press("ArrowRight")
            expect(splitter).to_have_attribute("aria-valuenow", "242")
            splitter.press("Space")
            expect(splitter).to_have_attribute("aria-valuenow", "254")
            return "Tablist arrows/Home/End and splitter Home/End/Enter/Space/Arrow/Shift+Arrow verified"
        finally:
            ctx.close()

    def _dialog_tab_trap():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()
            p.get_by_role("button", name="Instances", exact=True).click()
            expect(p.get_by_role("searchbox", name="Search instances")).to_be_visible()
            mgr = p.get_by_role("button", name="Manage folders", exact=True)
            mgr.click()
            dialog = p.get_by_role("dialog")
            expect(dialog).to_be_visible()
            for step in range(20):
                p.keyboard.press("Tab")
                info = active_element_info(p)
                assert info["inDialog"], f"Forward Tab step {step} escaped Manage folders dialog to {info}"
            for step in range(20):
                p.keyboard.press("Shift+Tab")
                info = active_element_info(p)
                assert info["inDialog"], f"Reverse Tab step {step} escaped Manage folders dialog to {info}"
            p.keyboard.press("Escape")
            expect(dialog).to_have_count(0)
            expect(mgr).to_be_focused()
            return "Manage folders dialog traps both Tab and Shift+Tab inside dialog"
        finally:
            ctx.close()

    report.run("keyboard.tab_and_reverse_tab.main", _full_cycle)
    report.run("keyboard.tablist_and_splitter", _tablist_and_splitter_keys)
    report.run("keyboard.tab_and_reverse_tab.dialog_trap", _dialog_tab_trap)


def check_escape_focus_restoration(
    browser, origin: str, bridge: str, report: AuditReport, errors: list[str], external: list[str]
) -> None:
    def _open_instances_page():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        p = ctx.new_page()
        p.set_default_timeout(6000)
        attach_hygiene(p, origin, errors, external)
        p.add_init_script(bridge)
        p.goto(origin)
        expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()
        p.get_by_role("button", name="Instances", exact=True).click()
        expect(p.get_by_role("searchbox", name="Search instances")).to_be_visible()
        return ctx, p

    def _search_escape():
        ctx, p = _open_instances_page()
        try:
            search = p.get_by_role("searchbox", name="Search instances")
            search.click()
            search.fill("no-such-profile-xyz")
            expect(p.get_by_text("No matching instances", exact=True)).to_be_visible()
            search.press("Escape")
            expect(search).to_have_value("")
            expect(search).to_be_focused()
            return "Search Escape clears query and preserves focus on searchbox"
        finally:
            ctx.close()

    def _hero_menus_and_credits():
        ctx, p = _open_instances_page()
        try:
            actions = p.get_by_role("button", name="Actions for Test instance", exact=True)
            actions.click()
            expect(p.get_by_role("menu")).to_be_visible()
            p.keyboard.press("Escape")
            expect(p.get_by_role("menu")).to_have_count(0)
            expect(actions).to_be_focused()

            picker = p.get_by_role("button", name=re.compile(r"^Choose scenery"))
            picker.click()
            expect(p.get_by_role("menu")).to_be_visible()
            p.keyboard.press("Escape")
            expect(p.get_by_role("menu")).to_have_count(0)
            expect(picker).to_be_focused()

            # Open Artwork credits via keyboard from scenery menu and verify Escape focus return.
            picker.press("ArrowDown")
            menu = p.get_by_role("menu")
            expect(menu).to_be_visible()
            expect(menu.get_by_role("menuitem").first).to_be_focused()
            p.keyboard.press("End")
            credits = menu.get_by_role("menuitem", name="Artwork credits", exact=True)
            expect(credits).to_be_focused()
            p.keyboard.press("Enter")
            credits_dialog = p.get_by_role("dialog")
            expect(credits_dialog).to_be_visible()
            expect(credits_dialog.get_by_role("heading", name="Artwork credits", exact=True)).to_be_visible()
            p.keyboard.press("Escape")
            expect(credits_dialog).to_have_count(0)
            expect(picker).to_be_focused()
            return "Hero Actions menu, Scenery menu, and Artwork credits dialog restore focus on Escape"
        finally:
            ctx.close()

    def _folder_manager_nested_escape():
        ctx, p = _open_instances_page()
        try:
            mgr = p.get_by_role("button", name="Manage folders", exact=True)
            mgr.click()
            dialog = p.get_by_role("dialog")
            expect(dialog).to_be_visible()

            # Nested create stage
            new_btn = dialog.get_by_role("button", name="New folder", exact=True)
            new_btn.click()
            expect(dialog.get_by_label("Folder name")).to_be_focused()
            p.keyboard.press("Escape")
            expect(dialog).to_be_visible()
            expect(new_btn).to_be_focused()

            # Nested rename stage
            rename_btn = dialog.get_by_role("button", name="Rename Survival folder", exact=True)
            rename_btn.click()
            expect(dialog.get_by_label("Folder name")).to_be_focused()
            p.keyboard.press("Escape")
            expect(dialog).to_be_visible()
            expect(rename_btn).to_be_focused()

            # Nested file-items stage
            file_btn = dialog.get_by_role("button", name="File items in this folder", exact=True)
            file_btn.click()
            expect(dialog.get_by_role("heading", name=re.compile(r"File items into"))).to_be_visible()
            p.keyboard.press("Escape")
            expect(dialog).to_be_visible()
            expect(file_btn).to_be_focused()

            # Outer dialog Escape restores trigger focus
            p.keyboard.press("Escape")
            expect(dialog).to_have_count(0)
            expect(mgr).to_be_focused()
            return "FolderManager Escape unwinds New/Rename/File stages to opener buttons, then closes to Manage folders"
        finally:
            ctx.close()

    def _compact_detail_escape():
        ctx, p = _open_instances_page()
        try:
            p.set_viewport_size({"width": 760, "height": 640})
            rail = p.locator(".lib-rail")
            main = p.locator(".lib-main")
            expect(rail).to_be_visible()
            expect(main).to_be_hidden()

            entry = p.locator(".rail-entry").first
            entry.click()
            expect(main).to_be_visible()
            expect(rail).to_be_hidden()
            expect(p.get_by_role("heading", name="Test instance", exact=True)).to_be_focused()
            p.keyboard.press("Escape")
            expect(rail).to_be_visible()
            expect(main).to_be_hidden()
            expect(entry).to_be_focused()

            # Collapsed folder fallback focus restoration
            folder = p.get_by_role("navigation", name="Library", exact=True).get_by_role(
                "button", name="Survival", exact=True
            )
            folder.press("ArrowLeft")
            expect(entry).to_be_hidden()
            p.locator(".compact-return").click()
            expect(main).to_be_visible()
            p.keyboard.press("Escape")
            expect(rail).to_be_visible()
            expect(folder).to_be_focused()
            return "Compact 760px Escape returns to rail and restores active entry or collapsed folder toggle focus"
        finally:
            ctx.close()

    report.run("escape_focus.search", _search_escape)
    report.run("escape_focus.hero_menus_and_credits", _hero_menus_and_credits)
    report.run("escape_focus.folder_manager_nested", _folder_manager_nested_escape)
    report.run("escape_focus.compact_list_detail", _compact_detail_escape)


CONTRAST_SCRIPT = """() => {
  function parseRgb(str) {
    const m = str && str.match(/rgba?\\((\\d+(?:\\.\\d+)?),\\s*(\\d+(?:\\.\\d+)?),\\s*(\\d+(?:\\.\\d+)?)(?:,\\s*(\\d+(?:\\.\\d+)?))?\\)/);
    if (!m) return null;
    return [parseFloat(m[1]), parseFloat(m[2]), parseFloat(m[3]), m[4] === undefined ? 1 : parseFloat(m[4])];
  }
  function blend(fg, bg) {
    const a = fg[3];
    return [
      fg[0] * a + bg[0] * (1 - a),
      fg[1] * a + bg[1] * (1 - a),
      fg[2] * a + bg[2] * (1 - a),
      1
    ];
  }
  function effectiveBg(el) {
    const stack = [];
    let cur = el;
    while (cur && cur.nodeType === 1) {
      const c = parseRgb(getComputedStyle(cur).backgroundColor);
      if (c && c[3] > 0) stack.push(c);
      cur = cur.parentElement;
    }
    let bg = [255, 255, 255, 1];
    for (let i = stack.length - 1; i >= 0; i--) bg = blend(stack[i], bg);
    return bg;
  }
  function lum(rgb) {
    const ch = rgb.slice(0, 3).map(v => {
      const s = v / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    });
    return 0.2126 * ch[0] + 0.7152 * ch[1] + 0.0722 * ch[2];
  }
  function ratio(fg, bg) {
    const l1 = lum(blend(fg, bg));
    const l2 = lum(bg);
    return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
  }
  const selectors = [
    '.action-btn.new-btn',
    '.switch-btn[aria-pressed="true"]',
    '.switch-btn[aria-pressed="false"]',
    '.rail-group-heading',
    '.rail-entry b',
    '.rail-entry small',
    '.lib-tab-btn[aria-selected="true"]',
    '.lib-tab-btn[aria-selected="false"]',
    '.lib-hero-play',
    '.context-heading',
    '.context-row dt',
    '.context-row dd',
    '.lib-secondary-btn',
    '.activity-top h2',
    '.activity-top > span',
    '.lib-detail-slot button.primary',
    '.lib-detail-slot p'
  ];
  const out = [];
  for (const sel of selectors) {
    const el = document.querySelector(sel);
    if (!el) continue;
    const cs = getComputedStyle(el);
    const fg = parseRgb(cs.color);
    const bg = effectiveBg(el);
    if (!fg) continue;
    out.push({
      sel,
      ratio: Math.round(ratio(fg, bg) * 100) / 100,
      fg: cs.color,
      bg: `rgb(${Math.round(bg[0])}, ${Math.round(bg[1])}, ${Math.round(bg[2])})`,
    });
  }
  return out;
}"""


MOTION_AUDIT_SCRIPT = """() => {
  const violations = [];
  for (const el of document.querySelectorAll('*')) {
    for (const pseudo of [null, '::before', '::after']) {
      const cs = getComputedStyle(el, pseudo);
      const td = cs.transitionDuration.split(',').map(s => parseFloat(s) || 0);
      const ad = cs.animationDuration.split(',').map(s => parseFloat(s) || 0);
      if (td.some(v => v > 0) || ad.some(v => v > 0)) {
        violations.push({
          tag: el.tagName,
          pseudo,
          cls: String(el.className || '').slice(0, 40),
          transitionDuration: cs.transitionDuration,
          animationDuration: cs.animationDuration,
        });
      }
    }
  }
  return violations;
}"""


def check_high_contrast_and_reduced_motion(
    browser, origin: str, bridge: str, report: AuditReport, errors: list[str], external: list[str]
) -> None:
    def _theme_contrast(scheme: str):
        ctx = browser.new_context(viewport={"width": 1040, "height": 760}, color_scheme=scheme)
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()
            rows = p.evaluate(CONTRAST_SCRIPT)
            assert rows, "No contrast sample elements found"
            failing = [r for r in rows if r["ratio"] < 4.5]
            assert not failing, f"{scheme} theme elements below 4.5:1 AA contrast: {failing}"
            min_row = min(rows, key=lambda r: r["ratio"])
            return f"{len(rows)} controls >= 4.5:1 (min {min_row['ratio']}:1 on {min_row['sel']})"
        finally:
            ctx.close()

    def _forced_colors():
        ctx = browser.new_context(
            viewport={"width": 1040, "height": 760},
            forced_colors="active",
        )
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()
            assert p.evaluate("matchMedia('(forced-colors: active)').matches"), "forced-colors media query did not match"

            p.get_by_role("button", name="Instances", exact=True).click()
            expect(p.get_by_role("searchbox", name="Search instances")).to_be_visible()
            p.evaluate("document.activeElement?.blur?.()")

            missing_focus = []
            visited = 0
            for _ in range(40):
                p.keyboard.press("Tab")
                info = p.evaluate(
                    """() => {
                        const el = document.activeElement;
                        if (!el || el === document.body) return { done: true };
                        const cs = getComputedStyle(el);
                        const bcs = getComputedStyle(el, '::before');
                        return {
                            done: false,
                            tag: el.tagName,
                            role: el.getAttribute('role'),
                            label: el.getAttribute('aria-label') || (el.innerText || '').trim().replace(/\\s+/g, ' ').slice(0, 35),
                            outlineStyle: cs.outlineStyle,
                            outlineWidth: parseFloat(cs.outlineWidth) || 0,
                            beforeWidth: parseFloat(bcs.width) || 0,
                            beforeBg: bcs.backgroundColor,
                        };
                    }"""
                )
                if info["done"]:
                    break
                visited += 1
                if info["role"] == "separator":
                    if info["beforeWidth"] <= 0:
                        missing_focus.append(info)
                elif info["outlineStyle"] == "none" or info["outlineWidth"] <= 0:
                    missing_focus.append(info)

            assert visited >= 15, f"Expected >= 15 tabbable controls in forced-colors mode, visited {visited}"
            assert not missing_focus, f"Controls missing visible focus ring under forced-colors: {missing_focus}"

            # Check hero primary button border, popup border/shadow, and dialog border/shadow.
            play_border = p.locator(".lib-hero-play").evaluate(
                "el => ({ w: parseFloat(getComputedStyle(el).borderTopWidth) || 0, s: getComputedStyle(el).borderTopStyle })"
            )
            assert play_border["w"] >= 1 and play_border["s"] != "none", f"Hero Play missing border under forced-colors: {play_border}"

            p.get_by_role("button", name="Actions for Test instance", exact=True).click()
            expect(p.get_by_role("menu")).to_be_visible()
            popup_style = p.locator(".lib-popup").evaluate(
                "el => ({ bw: parseFloat(getComputedStyle(el).borderTopWidth) || 0, shadow: getComputedStyle(el).boxShadow })"
            )
            assert popup_style["bw"] >= 1 and popup_style["shadow"] == "none", f"Popup forced-colors style invalid: {popup_style}"
            p.keyboard.press("Escape")

            p.get_by_role("button", name="Manage folders", exact=True).click()
            expect(p.get_by_role("dialog")).to_be_visible()
            dlg_style = p.locator(".fm-dialog").evaluate(
                "el => ({ bw: parseFloat(getComputedStyle(el).borderTopWidth) || 0, shadow: getComputedStyle(el).boxShadow })"
            )
            assert dlg_style["bw"] >= 1 and dlg_style["shadow"] == "none", f"FolderManager dialog forced-colors style invalid: {dlg_style}"
            p.keyboard.press("Escape")
            return f"forced-colors active verified across {visited} focused controls, hero Play, popup menu, and FolderManager dialog"
        finally:
            ctx.close()

    def _reduced_motion():
        ctx = browser.new_context(
            viewport={"width": 1040, "height": 760},
            reduced_motion="reduce",
        )
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()
            assert p.evaluate("matchMedia('(prefers-reduced-motion: reduce)').matches"), "reduced-motion media query did not match"

            base_violations = p.evaluate(MOTION_AUDIT_SCRIPT)
            assert not base_violations, f"Non-zero transition/animation in main view under reduced-motion: {base_violations[:5]}"

            p.get_by_role("button", name="Instances", exact=True).click()
            expect(p.get_by_role("searchbox", name="Search instances")).to_be_visible()

            p.get_by_role("button", name="Actions for Test instance", exact=True).click()
            expect(p.get_by_role("menu")).to_be_visible()
            menu_violations = p.evaluate(MOTION_AUDIT_SCRIPT)
            p.keyboard.press("Escape")
            assert not menu_violations, f"Non-zero transition/animation with Actions menu open: {menu_violations[:5]}"

            p.get_by_role("button", name="Manage folders", exact=True).click()
            expect(p.get_by_role("dialog")).to_be_visible()
            dlg_violations = p.evaluate(MOTION_AUDIT_SCRIPT)
            p.keyboard.press("Escape")
            assert not dlg_violations, f"Non-zero transition/animation with Manage folders dialog open: {dlg_violations[:5]}"

            return "0 non-zero transition/animation durations across main view, Actions menu, and FolderManager dialog"
        finally:
            ctx.close()

    report.run("contrast.dark_theme_aa", lambda: _theme_contrast("dark"))
    report.run("contrast.light_theme_aa", lambda: _theme_contrast("light"))
    report.run("high_contrast.forced_colors", _forced_colors)
    report.run("reduced_motion.zero_durations", _reduced_motion)


def check_enlarged_text_and_width_thresholds(
    browser, origin: str, bridge: str, report: AuditReport, errors: list[str], external: list[str]
) -> None:
    def _width_thresholds():
        ctx = browser.new_context(viewport={"width": 1280, "height": 800})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            # Initial rail width 254px and tight rail threshold <= 215px
            rail_w = p.locator(".lib-rail").evaluate("el => Math.round(el.getBoundingClientRect().width)")
            assert rail_w == 254, f"Expected initial rail width 254px, got {rail_w}px"
            splitter = p.get_by_role("separator", name="Library width", exact=True)
            splitter.focus()
            splitter.press("Home")
            assert p.locator(".search-kbd").evaluate("el => getComputedStyle(el).display") == "none", "Tight rail <=215px did not hide .search-kbd"
            splitter.press("Enter")

            # Detail stack threshold at 730px container width: 1027px (>730) vs 1026px (<=730)
            p.set_viewport_size({"width": 1027, "height": 640})
            wide_detail = p.evaluate(
                """() => {
                    const m = document.querySelector('.lib-main');
                    const cs = getComputedStyle(m);
                    return {
                        cw: m.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight),
                        cols: getComputedStyle(document.querySelector('.lib-below')).gridTemplateColumns.split(' ').length,
                        sceneVis: getComputedStyle(document.querySelector('.hero-scene-label')).display !== 'none',
                    };
                }"""
            )
            assert wide_detail["cw"] > 730 and wide_detail["cols"] == 2 and wide_detail["sceneVis"], f"Above 730px detail threshold failed: {wide_detail}"

            p.set_viewport_size({"width": 1026, "height": 640})
            stacked_detail = p.evaluate(
                """() => {
                    const m = document.querySelector('.lib-main');
                    const cs = getComputedStyle(m);
                    return {
                        cw: m.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight),
                        cols: getComputedStyle(document.querySelector('.lib-below')).gridTemplateColumns.split(' ').length,
                        sceneVis: getComputedStyle(document.querySelector('.hero-scene-label')).display !== 'none',
                    };
                }"""
            )
            assert stacked_detail["cw"] <= 730 and stacked_detail["cols"] == 1 and not stacked_detail["sceneVis"], f"At/below 730px detail stack threshold failed: {stacked_detail}"

            # Titlebar action-label threshold at 780px
            p.set_viewport_size({"width": 781, "height": 640})
            assert p.locator(".action-btn.new-btn .action-label").evaluate("el => getComputedStyle(el).display") != "none", "Titlebar label hidden above 780px"
            p.set_viewport_size({"width": 780, "height": 640})
            assert p.locator(".action-btn.new-btn .action-label").evaluate("el => getComputedStyle(el).display") == "none", "Titlebar label still visible at 780px"

            # Native Windows frames leave roughly 506 client pixels at 520px.
            p.set_viewport_size({"width": 506, "height": 640})
            expect(p.locator(".brand-title")).to_be_hidden()
            assert p.evaluate("document.documentElement.scrollWidth <= innerWidth"), "Titlebar overflows a narrow window"

            # Compact list/detail threshold at 760px: 761 wide vs 760 compact
            p.set_viewport_size({"width": 761, "height": 640})
            expect(p.locator(".lib-rail")).to_be_visible()
            expect(p.locator(".lib-main")).to_be_visible()
            expect(p.locator(".lib-split")).to_be_visible()
            expect(p.locator(".compact-return")).to_be_hidden()

            p.set_viewport_size({"width": 760, "height": 640})
            expect(p.locator(".lib-rail")).to_be_visible()
            expect(p.locator(".lib-main")).to_be_hidden()
            expect(p.locator(".lib-split")).to_be_hidden()
            expect(p.locator(".compact-return")).to_be_visible()

            # Narrow 390px detail open: context-list stacks to block, zero horizontal overflow
            p.set_viewport_size({"width": 390, "height": 640})
            p.locator(".compact-return").click()
            expect(p.locator(".lib-main")).to_be_visible()
            expect(p.locator(".lib-back-btn")).to_be_visible()
            ctx_display = p.locator(".context-list").evaluate("el => getComputedStyle(el).display")
            assert ctx_display == "block", f"Expected .context-list block at 390px (<=460px container), got {ctx_display}"
            p.locator(".lib-back-btn").click()
            expect(p.locator(".lib-rail")).to_be_visible()

            # Zero horizontal overflow across required P6 widths
            widths = (1280, 1040, 960, 781, 780, 761, 760, 737, 736, 735, 390)
            overflows = []
            for vw in widths:
                vh = 800 if vw == 1280 else 760 if vw == 1040 else 640
                p.set_viewport_size({"width": vw, "height": vh})
                ov = p.evaluate("document.documentElement.scrollWidth - window.innerWidth")
                if ov > 0:
                    overflows.append((vw, ov))
            assert not overflows, f"Horizontal overflow detected at widths: {overflows}"
            return "Rail 254/215px, titlebar 780px, compact 760px, detail stack 730px, narrow 460/390px and 11-width reflow verified"
        finally:
            ctx.close()

    def _scenery_menu_viewport_fit():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            clips = []
            for vw, vh in ((1280, 800), (1040, 760), (960, 640), (390, 640)):
                p.set_viewport_size({"width": vw, "height": vh})
                if vw <= 760 and not p.locator(".lib-main").is_visible():
                    p.locator(".compact-return").click()
                    expect(p.locator(".lib-main")).to_be_visible()
                picker = p.get_by_role("button", name=re.compile(r"^Choose scenery"))
                picker.click()
                expect(p.get_by_role("menu")).to_be_visible()
                box = p.locator(".lib-scenery-menu").evaluate(
                    """el => {
                        const r = el.getBoundingClientRect();
                        const cs = getComputedStyle(el);
                        return {
                            top: Math.round(r.top),
                            bottom: Math.round(r.bottom),
                            height: Math.round(r.height),
                            vh: window.innerHeight,
                            overflowY: cs.overflowY,
                            maxHeight: cs.maxHeight,
                        };
                    }"""
                )
                p.keyboard.press("Escape")
                if box["top"] < 0 or box["bottom"] > box["vh"]:
                    clips.append(
                        f"{vw}x{vh}: menu top={box['top']}px bottom={box['bottom']}px height={box['height']}px "
                        f"(viewport={box['vh']}px, overflow-y={box['overflowY']}, max-height={box['maxHeight']})"
                    )
            assert not clips, "Scenery menu overflows viewport without scroll containment: " + "; ".join(clips)
            return "Scenery menu fits within viewport at 1280x800, 1040x760, 960x640, 390x640"
        finally:
            ctx.close()

    def _enlarged_text_scaling():
        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            cdp = ctx.new_cdp_session(p)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            sample_js = """() => {
                const fs = sel => {
                    const el = document.querySelector(sel);
                    return el ? Math.round(parseFloat(getComputedStyle(el).fontSize) * 100) / 100 : null;
                };
                return {
                    root: fs(':root'),
                    activityH2: fs('.activity-top h2'),
                    titlebar: fs('.carbon-shell-titlebar'),
                    library: fs('.carbon-library'),
                    railEntry: fs('.rail-entry b'),
                    search: fs('.lib-search-input'),
                    tab: fs('.lib-tab-btn'),
                    context: fs('.context-list'),
                    compact: matchMedia('(max-width: 47.5rem)').matches,
                    mq760px: matchMedia('(max-width: 760px)').matches,
                };
            }"""

            base = p.evaluate(sample_js)
            cdp.send("Page.setFontSizes", {"fontSizes": {"standard": 24, "fixed": 20}})
            p.wait_for_timeout(100)
            at_150 = p.evaluate(sample_js)
            cdp.send("Page.setFontSizes", {"fontSizes": {"standard": 32, "fixed": 26}})
            p.wait_for_timeout(100)
            at_200 = p.evaluate(sample_js)

            # Verify zero horizontal overflow at 200% default font size across P6 widths
            overflows = []
            for vw in (1280, 1040, 960, 761, 760, 736, 390):
                p.set_viewport_size({"width": vw, "height": 640})
                ov = p.evaluate("document.documentElement.scrollWidth - window.innerWidth")
                if ov > 0:
                    overflows.append((vw, ov))
            assert not overflows, f"Horizontal overflow at 200% default font size: {overflows}"

            # Check whether primary UI typography actually scales when user enlarges default font size
            unscaled = []
            for key in ("titlebar", "library", "railEntry", "search", "tab", "context"):
                if at_150[key] < base[key] * 1.4 or at_200[key] < base[key] * 1.8:
                    unscaled.append(f"{key} {base[key]}px -> {at_150[key]}px@150% -> {at_200[key]}px@200%")

            assert not base["compact"] and at_150["compact"] and at_200["compact"]
            threshold_note = "47.5rem compact query responds to enlarged text at 1040px"
            assert not unscaled, (
                f"Hardcoded px fonts ignore browser/OS default font enlargement (root scaled "
                f"{base['root']}px -> {at_150['root']}px -> {at_200['root']}px, activityH2 "
                f"{base['activityH2']}px -> {at_150['activityH2']}px -> {at_200['activityH2']}px; "
                f"unscaled: {', '.join(unscaled)}; {threshold_note})"
            )
            return f"Typography scaled cleanly at 150% and 200% with zero overflow; {threshold_note}"
        finally:
            ctx.close()

    report.run("layout.width_thresholds", _width_thresholds)
    report.run("layout.scenery_menu_viewport_fit", _scenery_menu_viewport_fit)
    report.run("layout.enlarged_text_scaling", _enlarged_text_scaling)


def check_emulated_device_scales(
    browser, origin: str, bridge: str, report: AuditReport, errors: list[str], external: list[str]
) -> None:
    cases = [
        (1.0, 1280, 800),
        (1.0, 1040, 760),
        (1.25, 1040, 760),
        (1.25, 1024, 640),
        (1.5, 960, 640),
        (1.5, 853, 533),
    ]

    def _run_scale(scale: float, vw: int, vh: int):
        ctx = browser.new_context(viewport={"width": vw, "height": vh}, device_scale_factor=scale)
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()

            dpr = p.evaluate("window.devicePixelRatio")
            assert abs(dpr - scale) < 1e-6, f"Expected devicePixelRatio {scale}, got {dpr}"

            geom = p.evaluate(
                """() => {
                    const rail = document.querySelector('.lib-rail').getBoundingClientRect();
                    const main = document.querySelector('.lib-main').getBoundingClientRect();
                    const play = document.querySelector('.lib-hero-play').getBoundingClientRect();
                    return {
                        docOvf: document.documentElement.scrollWidth - window.innerWidth,
                        railRight: Math.round(rail.right),
                        mainLeft: Math.round(main.left),
                        playTop: Math.round(play.top),
                        playBottom: Math.round(play.bottom),
                        playRight: Math.round(play.right),
                        vw: window.innerWidth,
                        vh: window.innerHeight,
                    };
                }"""
            )
            assert geom["docOvf"] <= 0, f"Horizontal overflow {geom['docOvf']}px at scale {scale} {vw}x{vh}"
            assert geom["railRight"] <= geom["mainLeft"] + 1, f"Rail overlaps main pane: {geom}"
            assert 0 <= geom["playTop"] and geom["playBottom"] <= geom["vh"] and geom["playRight"] <= geom["vw"], (
                f"Primary Play button outside viewport at scale {scale} {vw}x{vh}: {geom}"
            )

            # Check Actions menu fits within viewport
            p.get_by_role("button", name="Actions for Sample world", exact=True).click()
            expect(p.get_by_role("menu")).to_be_visible()
            act_box = p.locator(".lib-popup").evaluate(
                "el => { const r = el.getBoundingClientRect(); return { top: Math.round(r.top), bottom: Math.round(r.bottom), left: Math.round(r.left), right: Math.round(r.right) }; }"
            )
            p.keyboard.press("Escape")
            assert 0 <= act_box["top"] and act_box["bottom"] <= vh and 0 <= act_box["left"] and act_box["right"] <= vw, (
                f"Actions menu clipped outside viewport at scale {scale} {vw}x{vh}: {act_box}"
            )

            # Check Manage folders dialog fits within viewport
            p.get_by_role("button", name="Manage folders", exact=True).click()
            expect(p.get_by_role("dialog")).to_be_visible()
            fm_box = p.locator(".fm-dialog").evaluate(
                "el => { const r = el.getBoundingClientRect(); return { top: Math.round(r.top), bottom: Math.round(r.bottom), left: Math.round(r.left), right: Math.round(r.right) }; }"
            )
            p.keyboard.press("Escape")
            assert 0 <= fm_box["top"] and fm_box["bottom"] <= vh and 0 <= fm_box["left"] and fm_box["right"] <= vw, (
                f"Manage folders dialog clipped at scale {scale} {vw}x{vh}: {fm_box}"
            )
            return f"dpr={dpr}, 0px overflow, panes/Play/Actions/FolderManager fit within {vw}x{vh}"
        finally:
            ctx.close()

    def _run_scale_scenery(scale: float, vw: int, vh: int):
        ctx = browser.new_context(viewport={"width": vw, "height": vh}, device_scale_factor=scale)
        try:
            p = ctx.new_page()
            p.set_default_timeout(6000)
            attach_hygiene(p, origin, errors, external)
            p.add_init_script(bridge)
            p.goto(origin)
            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()
            p.get_by_role("button", name=re.compile(r"^Choose scenery")).click()
            expect(p.get_by_role("menu")).to_be_visible()
            sc_box = p.locator(".lib-scenery-menu").evaluate(
                "el => { const r = el.getBoundingClientRect(); return { top: Math.round(r.top), bottom: Math.round(r.bottom), left: Math.round(r.left), right: Math.round(r.right), height: Math.round(r.height) }; }"
            )
            p.keyboard.press("Escape")
            assert 0 <= sc_box["top"] and sc_box["bottom"] <= vh and 0 <= sc_box["left"] and sc_box["right"] <= vw, (
                f"Scenery menu clipped outside {vw}x{vh} at scale {scale}: "
                f"top={sc_box['top']}px bottom={sc_box['bottom']}px height={sc_box['height']}px"
            )
            return f"Scenery menu fits within {vw}x{vh} at scale {scale}"
        finally:
            ctx.close()

    for scale, vw, vh in cases:
        report.run(f"device_scale.{scale}x_{vw}x{vh}.layout", lambda s=scale, w=vw, h=vh: _run_scale(s, w, h))
        report.run(f"device_scale.{scale}x_{vw}x{vh}.scenery_menu", lambda s=scale, w=vw, h=vh: _run_scale_scenery(s, w, h))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", help="Installed Chromium browser channel, for example msedge")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[1]
    dist_dir = repo_root / "dist"
    if not (dist_dir / "index.html").is_file():
        parser.error(f"Missing built frontend at {dist_dir / 'index.html'}")

    bridge = load_combined_library_bridge(Path(__file__).resolve().parent)
    report = AuditReport()
    errors: list[str] = []
    external_requests: list[str] = []

    handler = partial(QuietHandler, directory=dist_dir)
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        origin = f"http://127.0.0.1:{server.server_port}/"
        try:
            with sync_playwright() as pw:
                browser = pw.chromium.launch(channel=args.channel)
                try:
                    check_shift_f10(browser, origin, bridge, report, errors, external_requests)
                    check_tab_and_reverse_tab(browser, origin, bridge, report, errors, external_requests)
                    check_escape_focus_restoration(browser, origin, bridge, report, errors, external_requests)
                    check_high_contrast_and_reduced_motion(browser, origin, bridge, report, errors, external_requests)
                    check_enlarged_text_and_width_thresholds(browser, origin, bridge, report, errors, external_requests)
                    check_emulated_device_scales(browser, origin, bridge, report, errors, external_requests)

                    def _hygiene():
                        ctx = browser.new_context(viewport={"width": 1040, "height": 760})
                        try:
                            p = ctx.new_page()
                            p.set_default_timeout(6000)
                            attach_hygiene(p, origin, errors, external_requests)
                            p.add_init_script(bridge)
                            p.goto(origin)
                            expect(p.get_by_role("searchbox", name="Search worlds")).to_be_visible()
                            media_count = p.locator("video,audio").count()
                        finally:
                            ctx.close()
                        assert not errors, f"Page errors observed: {errors}"
                        assert not external_requests, f"External network requests observed: {external_requests}"
                        assert media_count == 0, f"Unexpected <video>/<audio> elements: {media_count}"
                        return "0 page errors, 0 external requests, 0 video/audio elements"

                    report.run("runtime.hygiene", _hygiene)
                finally:
                    browser.close()
        finally:
            server.shutdown()

    total = len(report.passed) + len(report.failed)
    print(f"\nSummary: {len(report.passed)}/{total} passed, {len(report.failed)} failed")
    return 0 if not report.failed else 1


if __name__ == "__main__":
    sys.exit(main())
