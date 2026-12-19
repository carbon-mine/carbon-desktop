#!/usr/bin/env python3
"""Exercise live GPUI controls through an existing private AT-SPI desktop session."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib

UNAVAILABLE_ACCOUNT = (
    "Minecraft account sign-in is not configured in this build. "
    "No account can be added or changed here."
)

# The visible guidance under each Library mode radio in App settings. CDESK-132
# attaches it to the radio itself, so AT-SPI must expose it as the Description.
WORLDS_GUIDANCE = (
    "Foreground named local worlds and recommend one on Home. "
    "Create, copy, delete and direct launch remain unavailable until those operations are qualified."
)
INSTANCES_GUIDANCE = (
    "List and create instances, keep imported and server-bound instances, "
    "and manage worlds inside the selected instance."
)


def descendants(element):
    yield element
    for index in range(element.get_child_count()):
        child = element.get_child_at_index(index)
        if child is not None:
            yield from descendants(child)


def describe(root, path, attempts=3):
    for attempt in range(1, attempts + 1):
        try:
            nodes = [
                {"role": node.get_role_name(), "name": node.get_name(),
                 "interfaces": node.get_interfaces()}
                for node in descendants(root)
            ]
            break
        except GLib.Error:
            if attempt == attempts:
                raise
            # A committed render can replace a platform element mid-enumeration.
            time.sleep(0.25)
    path.write_text(json.dumps(nodes, ensure_ascii=False, indent=2), encoding="utf-8")
    return len(nodes)


def enable_atspi_bus():
    """Enable AT-SPI on a fresh session bus so AccessKit publishes its tree."""
    if os.environ.get("AT_SPI_BUS_ADDRESS"):
        return
    from gi.repository import Gio
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    bus.call_sync(
        "org.a11y.Bus",
        "/org/a11y/bus",
        "org.freedesktop.DBus.Properties",
        "Set",
        GLib.Variant(
            "(ssv)", ("org.a11y.Status", "IsEnabled", GLib.Variant("b", True))
        ),
        GLib.VariantType.new("()"),
        Gio.DBusCallFlags.NONE,
        5000,
        None,
    )


def run(executable, evidence, activate_x11, expect_unavailable_account=False):
    evidence.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="carbon-atspi-fixture-") as directory:
        private = Path(directory)
        output = (evidence / "linux-app.log").open("w", encoding="utf-8")
        app = subprocess.Popen(
            [executable, "--comparison-review", "--ready-file", str(private / "ready")],
            env={**os.environ, "TMPDIR": directory},
            stdout=output,
            stderr=subprocess.STDOUT,
        )

        def wait(read, detail, seconds=15):
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                if app.poll() is not None:
                    raise RuntimeError(f"GPUI exited with {app.returncode}. Inspect linux-app.log.")
                try:
                    context = GLib.MainContext.default()
                    while context.pending():
                        context.iteration(False)
                    result = read()
                    if result:
                        return result
                except GLib.Error:
                    pass  # A committed render can replace a platform element between calls.
                time.sleep(0.12)
            raise RuntimeError(detail() if callable(detail) else detail)

        def window(name):
            for item in descendants(Atspi.get_desktop(0)):
                if item.get_role_name() == "frame" and item.get_name() == name:
                    return item
            return None

        def foreground(title):
            if not activate_x11:
                return
            result = subprocess.run(
                ["xdotool", "search", "--sync", "--onlyvisible", "--all", "--pid", str(app.pid), "--name", title],
                check=True, capture_output=True, text=True, timeout=15,
            )
            identifier = result.stdout.splitlines()[0]
            subprocess.run(["xdotool", "windowactivate", "--sync", identifier], check=True, timeout=10)
            subprocess.run(["xdotool", "windowfocus", "--sync", identifier], check=True, timeout=10)
            # Wake the idle offscreen X11 loop without changing app or input state.
            subprocess.run(["xdotool", "key", "Shift_L"], check=True, timeout=10)

        def named(root, name, role=None):
            return next((element for element in descendants(root)
                         if element.get_name() == name
                         and (role is None or element.get_role_name() == role)), None)

        def activate(control):
            action = control.get_action_iface()
            assert action is not None and action.get_n_actions() > 0
            assert action.do_action(0)

        def set_text(control, value):
            editable = control.get_editable_text_iface()
            assert editable is not None, control.get_interfaces()
            assert editable.set_text_contents(value)
            wait(lambda: text(control) == value, f"Text update to {value!r} did not reach GPUI.")

        def text(control):
            control.clear_cache()
            readable = control.get_text_iface()
            return Atspi.Text.get_text(readable, 0, readable.get_character_count())

        def has_state(control, state):
            control.clear_cache()
            return control.get_state_set().contains(state)

        def key(keys):
            assert activate_x11
            subprocess.run(["xdotool", "key", keys], check=True, timeout=10)

        def focused_names(root):
            try:
                held = [f"{node.get_role_name()} {node.get_name()!r}"
                        for node in descendants(root)
                        if has_state(node, Atspi.StateType.FOCUSED)]
            except GLib.Error:
                return "unreadable AT-SPI state"
            return ", ".join(held) if held else "nothing"

        missing_focus = []

        def verify_focus(control, label):
            try:
                wait(lambda: has_state(control, Atspi.StateType.FOCUSED), label, seconds=3)
            except RuntimeError:
                if app.poll() is not None:
                    raise
                missing_focus.append(label)

        try:
            main = wait(lambda: window("Carbon Desktop"), "Carbon GPUI did not register a frame.")
            foreground("Carbon Desktop")
            if expect_unavailable_account:
                account = wait(lambda: named(main, "Minecraft account", "push button"),
                               "Missing neutral account button for an unconfigured build.")
                assert named(main, "Sign in with Microsoft", "push button") is None
                activate(account)
                dialog = wait(lambda: window("Minecraft account"), "Account frame missing.")
                foreground("Minecraft account")
                wait(lambda: named(dialog, "Minecraft account", "heading"),
                     "Account dialog did not identify itself as the account window.")
                wait(lambda: named(dialog, UNAVAILABLE_ACCOUNT),
                     "Account dialog did not explain unavailable sign-in.")
                assert named(dialog, "Sign in with Microsoft", "push button") is None
                assert named(dialog, "Open Minecraft Launcher", "push button") is None
                assert named(dialog, "Open in browser", "push button") is None
                close = wait(lambda: named(dialog, "Close", "push button"),
                             "Unavailable account dialog has no Close action.")
                activate(close)
                wait(lambda: window("Minecraft account") is None, "Account dialog did not close.")
                foreground("Carbon Desktop")
                print("PASS unconfigured account button, neutral unavailable state, and Close.")
            search = wait(lambda: named(main, "Find an instance"), "Missing actual GPUI search.")
            main_count = describe(main, evidence / "linux-main-tree.json")
            assert main_count >= 100

            # CDESK-132: both Library mode radios must expose their visible
            # guidance as the AT-SPI Description while keeping their name, role
            # and the saved mode. This is protocol evidence only; speech is a
            # separate requirement recorded in the CDESK-132 packet.
            activate(wait(lambda: named(main, "App settings", "push button"),
                          "Missing the App settings command."))
            settings = wait(lambda: window("App settings"), "App settings frame missing.")
            foreground("App settings")
            wait(lambda: named(settings, "Library mode", "heading"),
                 "App settings did not expose its Library mode heading.")
            for name, guidance in (("Worlds", WORLDS_GUIDANCE),
                                   ("Instances", INSTANCES_GUIDANCE)):
                radio = wait(lambda: named(settings, name, "radio button"),
                             f"Missing the {name} Library mode radio.")
                radio.clear_cache()
                assert radio.get_name() == name, radio.get_name()
                assert radio.get_description() == guidance, (
                    f"{name} radio description {radio.get_description()!r} != {guidance!r}")

            def checked(name):
                radio = named(settings, name, "radio button")
                return radio is not None and has_state(radio, Atspi.StateType.CHECKED)

            def saved_mode(path):
                try:
                    return json.loads(path.read_text(encoding="utf-8"))["mode"]
                except (OSError, ValueError, KeyError):
                    return None

            wait(lambda: checked("Instances") and not checked("Worlds"),
                 "App settings did not expose the seeded Instances mode.")
            activate(wait(lambda: named(settings, "Worlds", "radio button"),
                          "Missing the Worlds mode radio."))
            wait(lambda: checked("Worlds") and not checked("Instances"),
                 "The Worlds radio did not become the chosen mode.")
            mode_file = next(private.glob(
                "carbon-gpui-review-*/library/personal/library-mode.json"))
            wait(lambda: saved_mode(mode_file) == "worlds", "Worlds mode was not saved.")
            activate(wait(lambda: named(settings, "Instances", "radio button"),
                          "Missing the Instances mode radio."))
            wait(lambda: checked("Instances") and not checked("Worlds"),
                 "The Instances radio did not become the chosen mode.")
            wait(lambda: saved_mode(mode_file) == "instances", "Instances mode was not restored.")
            activate(wait(lambda: named(settings, "Close", "push button"),
                          "App settings has no Close action."))
            wait(lambda: window("App settings") is None, "App settings did not close.")
            foreground("Carbon Desktop")
            print("PASS AT-SPI Library mode radios expose both guidance descriptions, "
                  "keep their names and switch the saved mode.")
            def focused_search():
                control = named(main, "Find an instance")
                component = control.get_component_iface() if control is not None else None
                return control if component is not None and component.grab_focus() else None

            search = wait(focused_search,
                          "Search input could not take focus after App settings closed.")
            option_name = "Review instance 099, Vanilla 24w14a"

            # CDESK-132: accesskit_atspi_common 0.21.1 maps Role::Status to
            # StatusBar. Count every occurrence of the rail label, including
            # any duplicate with a different role. The all-filed case needs
            # view.rs's synthetic section test; these 100 instances are unfiled.
            def wait_for_results(*, empty):
                expected = [Atspi.Role.STATUS_BAR] if empty else []
                last = "no complete tree read"
                matched = False

                def poll():
                    nonlocal last, matched
                    # Require consecutive polls, resetting even on a GLib.Error
                    # when a render replaces a node during enumeration.
                    previous, matched = matched, False
                    roles = []
                    option = None
                    for node in descendants(main):
                        name = node.get_name()
                        if name == "No matching instances":
                            roles.append(node.get_role())
                        elif name == option_name:
                            option = node
                    last = f"no-match roles={roles}, 099 present={option is not None}"
                    matched = roles == expected and (option is None) == empty
                    if previous and matched:
                        return True if empty else option

                return wait(poll, lambda: f"Expected no-match roles={expected}, "
                            f"099 present={not empty}. Last observed {last}.")

            set_text(search, "no-matching-instances-probe")
            wait_for_results(empty=True)
            set_text(search, "099")
            verify_focus(search, "Search")
            option = wait_for_results(empty=False)
            print("PASS AT-SPI exposed one no-match status and cleared it when 099 returned.")
            if activate_x11:
                # CDESK-62 real-keyboard leg. The filtered entry must not
                # already hold focus, so the FOCUSED assertions below can only
                # pass from the actual keypresses, never from the programmatic
                # focus and accessibility actions used elsewhere in this check.
                # Source basis for the stop order: the library rail paint
                # order in crates/gpui-launcher/src/view.rs is the search
                # input, then the folder command row ("New folder", plus
                # "Manage folders" once any folder exists), then the grouped
                # list. Every folder heading is its own tab stop
                # (library_folders.rs heading_focus), so the grouped headings
                # ("<folder> folder, Instances", "Ungrouped folder, Instances")
                # are real stops between the commands and the instance rows.
                # gpui focus_next/focus_prev visit tab stops in paint order and
                # the single-line search propagates the tab keybinding to the
                # Root handler, so the walk below must pass those stops.
                def focus_is(name, expected=True):
                    control = named(main, name)
                    return control is not None and has_state(control, Atspi.StateType.FOCUSED) == expected

                def focused_control():
                    try:
                        for node in descendants(main):
                            if has_state(node, Atspi.StateType.FOCUSED):
                                return node
                    except GLib.Error:
                        return None
                    return None

                def focused_name():
                    node = focused_control()
                    return None if node is None else node.get_name()

                foreground("Carbon Desktop")
                assert named(main, option_name) is not None, "Filtered entry disappeared after filtering."
                assert not focus_is(option_name, True), (
                    f"Filtered entry already focused before any keypress; "
                    f"focus sits on {focused_names(main)}.")
                wait(lambda: focus_is("Find an instance"),
                     lambda: f"Search lost focus before the keyboard leg; "
                             f"focus sits on {focused_names(main)}.", seconds=3)
                wait(lambda: (node := named(main, "New folder")) is not None
                     and has_state(node, Atspi.StateType.ENABLED),
                     lambda: "Folder command never became an enabled tab stop; "
                             f"focus sits on {focused_names(main)}.", seconds=10)
                key("Tab")
                wait(lambda: focus_is("New folder"),
                     lambda: "Tab from the search did not stop on the painted folder "
                             f"command; focus sits on {focused_names(main)}.", seconds=10)
                walked = ["New folder"]
                if named(main, "Manage folders") is not None:
                    key("Tab")
                    wait(lambda: focus_is("Manage folders"),
                         lambda: "Tab past New folder did not stop on Manage folders; "
                                 f"focus sits on {focused_names(main)}.", seconds=10)
                    walked.append("Manage folders")
                for _ in range(6):
                    before = walked[-1]
                    key("Tab")

                    def moved():
                        name = focused_name()
                        return name if name not in (None, before) else None

                    stop = wait(moved,
                                lambda: "Tab left no control focused or kept the "
                                        f"previous stop; focus sits on {focused_names(main)}.",
                                seconds=10)
                    walked.append(stop)
                    if stop == option_name:
                        break
                    role = focused_control().get_role_name() if focused_control() is not None else None
                    assert role == "list item" and stop.endswith(", Instances"), (
                        "Unexpected stop between the folder commands and the filtered "
                        f"row: {role} {stop!r}; focus sits on {focused_names(main)}.")
                else:
                    raise RuntimeError("Tab never reached the filtered entry past the "
                                       f"folder headings; focus sits on {focused_names(main)}.")
                for previous in reversed(walked[:-1]):
                    key("shift+Tab")
                    wait(lambda: focus_is(previous),
                         lambda: f"Shift+Tab did not return focus to {previous!r}; "
                                 f"focus sits on {focused_names(main)}.", seconds=10)
                key("shift+Tab")
                wait(lambda: focus_is("Find an instance"),
                     lambda: "Shift+Tab past the folder stops did not return focus "
                             f"to the search; focus sits on {focused_names(main)}.", seconds=10)
                print("PASS real-keyboard Tab through the folder commands and headings to the filtered entry and Shift+Tab return.")
                option = wait(lambda: named(main, option_name), "Filtered profile missing after keyboard traversal.")
            activate(option)
            wait(lambda: named(main, "Review instance 099", "heading"),
                 "AT-SPI selection did not update the real profile detail.")
            assert has_state(option, Atspi.StateType.SELECTED)

            new = wait(lambda: named(main, "New instance") or named(main, "+  New instance"),
                       "New instance command missing.")
            activate(new)
            popup = wait(lambda: window("New vanilla instance"), "Create frame missing.")
            foreground("New vanilla instance")
            editor = wait(lambda: named(popup, "Instance name"), "Editable profile name missing.")
            popup_count = describe(popup, evidence / "linux-dialog-tree.json")
            for field in ("Maximum memory (MiB)", "Window width", "Window height"):
                assert text(named(popup, field))
            default_version = named(popup, "26.3")
            assert default_version.get_component_iface().grab_focus()
            verify_focus(default_version, "Minecraft version choice")
            save = named(popup, "Create instance")
            activate(save)
            wait(lambda: any(item.get_name().startswith("Could not save this instance")
                             for item in descendants(popup)),
                 "Rejected Create did not expose an alert.")
            set_text(editor, "AccessKit verification fixture")
            activate(save)
            wait(lambda: window("New vanilla instance") is None, "Valid form did not close.")
            wait(lambda: named(main, "AccessKit verification fixture", "heading"),
                 "Created profile did not appear in the real detail view.")
            profile_file = next(private.glob("carbon-gpui-review-*/library/personal/profiles.json"))
            matches = [p for p in json.loads(profile_file.read_text())["profiles"]
                       if p["name"] == "AccessKit verification fixture"]
            assert len(matches) == 1
            print(f"AT-SPI main nodes={main_count} dialog nodes={popup_count}. "
                  "Search value, filter, selection, dialog, validation and persistence verified.")
            if missing_focus:
                raise RuntimeError(f"AT-SPI focused state did not reach: {', '.join(missing_focus)}")
            print("PASS AT-SPI search and version-choice focus.")
        finally:
            app.terminate()
            app.wait(timeout=8)
            output.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--activate-x11", action="store_true", help="Activate the disposable X11 fixture with xdotool")
    parser.add_argument("--expect-unavailable-account", action="store_true",
                        help="Check the account window in a build without a Microsoft registration")
    args = parser.parse_args()
    Atspi.init()
    enable_atspi_bus()
    run(args.executable.resolve(), args.evidence.resolve(), args.activate_x11,
        args.expect_unavailable_account)
