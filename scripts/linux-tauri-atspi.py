#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Narrow Linux AT-SPI smoke for the actual Tauri --comparison-review Library.

Launches only the executable passed on the command line with
`--comparison-review` inside an isolated virtual display (Xvfb + Openbox +
private D-Bus/AT-SPI session, matching `.github/workflows/desktop-ci.yml`)
unless `--existing-session` is explicitly requested. Validates:

  1. A `Carbon Desktop` top-level frame owned by the launched process.
  2. An accessible `list` named `All instances`.
  3. An enabled seeded row (`Vanilla survival`, plus `Review instance 001`
     when present) strictly inside that list.
  4. Focus or selection on a seeded row (AT-SPI `FOCUSED` after `grab_focus`,
     or `SELECTED` / `aria-current=true` / detail `heading` transition after
     activating `Review instance 001`).

Cleans up only processes spawned by this invocation. Uses private temporary
directories for HOME/TMPDIR/XDG_* so no personal data is read or written.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from typing import Any, Callable, Iterable, Iterator

APP_TITLE = "Carbon Desktop"
EXPECTED_LIST_NAME = "All instances"
SEEDED_PRIMARY_ROW = "Vanilla survival"
SEEDED_TARGET_ROW = "Review instance 001"
COMPARISON_FLAG = "--comparison-review"

MIN_TIMEOUT_SECONDS = 5.0
MAX_TIMEOUT_SECONDS = 300.0
DEFAULT_TIMEOUT_SECONDS = 90.0
MIN_READY_TIMEOUT_SECONDS = 2.0
DEFAULT_READY_TIMEOUT_SECONDS = 30.0
ACTION_VERIFY_TIMEOUT_SECONDS = 6.0
CLEANUP_GRACE_SECONDS = 5.0
CLEANUP_KILL_WAIT_SECONDS = 5.0
POLL_INTERVAL_SECONDS = 0.12
OPENBOX_STARTUP_SECONDS = 1.0
MAX_TREE_NODES = 2000
MAX_TREE_DEPTH = 32
MAX_LOG_TAIL_LINES = 40
MAX_LOG_TAIL_BYTES = 32 * 1024

ACTIONABLE_ROW_ROLES = frozenset(
    {"push button", "button", "toggle button", "link"}
)
CONTAINER_ROW_ROLES = frozenset({"list item", "row", "option", "menu item"})
ALLOWED_ROW_ROLES = ACTIONABLE_ROW_ROLES | CONTAINER_ROW_ROLES

SAFE_PASSTHROUGH_ENV = (
    "PATH",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LD_LIBRARY_PATH",
)
EXISTING_SESSION_ENV = (
    "DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
    "AT_SPI_BUS_ADDRESS",
)
ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
HOME_PATH_RE = re.compile(r"/home/[^/\s\"']+")
TMP_MKTEMP_RE = re.compile(r"/tmp/tmp\.[A-Za-z0-9_.-]+")
TMP_DBUS_RE = re.compile(r"/tmp/dbus-[A-Za-z0-9_.-]+")
REVIEW_DIR_RE = re.compile(r"carbon-(?:desktop|tauri)-(?:review|atspi)-[A-Za-z0-9_.-]+")
TOKEN_RE = re.compile(r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})\b")


class SmokeError(RuntimeError):
    """Raised when the AT-SPI smoke check fails or times out."""


def normalize_label(text: str | None) -> str:
    if not text:
        return ""
    return " ".join(text.split())


def is_all_instances_list(role_name: str, name: str) -> bool:
    return (
        role_name.strip().lower() == "list"
        and normalize_label(name).lower() == EXPECTED_LIST_NAME.lower()
    )


def is_seeded_row_match(role_name: str, name: str, expected_name: str) -> bool:
    role = role_name.strip().lower()
    if role not in ALLOWED_ROW_ROLES:
        return False
    return expected_name.lower() in normalize_label(name).lower()


def validate_executable(raw: Path) -> Path:
    text = str(raw).strip()
    if not text:
        raise SmokeError("Executable path must not be empty.")
    candidate = raw.expanduser()
    if not candidate.exists():
        raise SmokeError(f"Executable does not exist: {raw}")
    if not candidate.is_file():
        raise SmokeError(f"Executable path is not a regular file: {raw}")
    resolved = candidate.resolve()
    if not resolved.is_file():
        raise SmokeError(f"Resolved executable is not a regular file: {resolved}")
    if os.name == "posix" and not os.access(resolved, os.X_OK):
        raise SmokeError(f"Executable is not marked executable: {resolved}")
    return resolved


def validate_timeout(value: float, minimum: float, maximum: float, name: str) -> float:
    if not (value == value and value not in (float("inf"), float("-inf"))):
        raise SmokeError(f"{name} must be a finite number.")
    if value < minimum or value > maximum:
        raise SmokeError(
            f"{name} must be between {minimum:g} and {maximum:g} seconds (got {value:g})."
        )
    return value


def find_lavapipe_icd(icd_dir: Path = Path("/usr/share/vulkan/icd.d")) -> Path | None:
    if not icd_dir.is_dir():
        return None
    matches = sorted(icd_dir.glob("lvp_icd*.json"))
    for match in matches:
        if match.is_file():
            return match
    return None


def redact_text(text: str, extra_paths: Iterable[str] = ()) -> str:
    cleaned = ANSI_RE.sub("", text)
    replacements = [
        *((path, "<private>") for path in extra_paths if path),
        (os.environ.get("HOME", ""), "<home>"),
        (os.environ.get("TMPDIR", ""), "<tmp>"),
        (os.environ.get("RUNNER_TEMP", ""), "<runner-temp>"),
        (os.environ.get("GITHUB_WORKSPACE", ""), "<workspace>"),
    ]
    for value, label in replacements:
        if value:
            cleaned = cleaned.replace(value, label)
    cleaned = HOME_PATH_RE.sub("<home>", cleaned)
    cleaned = REVIEW_DIR_RE.sub("carbon-<redacted>", cleaned)
    cleaned = TMP_MKTEMP_RE.sub("/tmp/<redacted>", cleaned)
    cleaned = TMP_DBUS_RE.sub("/tmp/dbus-<redacted>", cleaned)
    cleaned = TOKEN_RE.sub("<redacted-token>", cleaned)
    return cleaned


def sanitized_log_tail(
    path: Path,
    extra_paths: Iterable[str] = (),
    max_lines: int = MAX_LOG_TAIL_LINES,
    max_bytes: int = MAX_LOG_TAIL_BYTES,
) -> str:
    if not path.is_file():
        return f"{path.name} was not produced."
    with path.open("rb") as handle:
        handle.seek(0, os.SEEK_END)
        size = handle.tell()
        handle.seek(max(0, size - max_bytes))
        raw = handle.read()
    text = redact_text(raw.decode("utf-8", errors="replace"), extra_paths=extra_paths)
    lines = text.splitlines()[-max_lines:]
    return "\n".join(lines) if lines else "(empty log)"


def prepare_private_dirs(private_dir: Path, *, write_a11y_service: bool) -> dict[str, Path]:
    paths = {
        "home": private_dir / "home",
        "runtime": private_dir / "runtime",
        "tmp": private_dir / "tmp",
        "config": private_dir / "config",
        "cache": private_dir / "cache",
        "data": private_dir / "data",
        "share": private_dir / "session-share",
    }
    for key in ("home", "runtime", "tmp", "config", "cache", "data"):
        paths[key].mkdir(parents=True, exist_ok=True)
    if os.name == "posix":
        os.chmod(private_dir, 0o700)
        os.chmod(paths["runtime"], 0o700)
    if write_a11y_service:
        service_dir = paths["share"] / "dbus-1" / "services"
        service_dir.mkdir(parents=True, exist_ok=True)
        service_file = service_dir / "org.a11y.Bus.service"
        service_file.write_text(
            "[D-BUS Service]\n"
            "Name=org.a11y.Bus\n"
            "Exec=/usr/libexec/at-spi-bus-launcher --a11y=1 --screen-reader=1\n",
            encoding="utf-8",
        )
    return paths


def build_isolated_env(
    base_env: dict[str, str],
    private_dir: Path,
    *,
    write_a11y_service: bool,
    keep_session_vars: bool,
) -> dict[str, str]:
    dirs = prepare_private_dirs(private_dir, write_a11y_service=write_a11y_service)
    env: dict[str, str] = {}
    for key in SAFE_PASSTHROUGH_ENV:
        if key in base_env:
            env[key] = base_env[key]
    if keep_session_vars:
        for key in EXISTING_SESSION_ENV:
            if key in base_env:
                env[key] = base_env[key]
    env["HOME"] = str(dirs["home"])
    env["TMPDIR"] = str(dirs["tmp"])
    env["XDG_CONFIG_HOME"] = str(dirs["config"])
    env["XDG_CACHE_HOME"] = str(dirs["cache"])
    env["XDG_DATA_HOME"] = str(dirs["data"])
    env["XDG_RUNTIME_DIR"] = str(dirs["runtime"])
    if write_a11y_service:
        env["XDG_DATA_DIRS"] = f"{dirs['share']}:/usr/local/share:/usr/share"
    elif "XDG_DATA_DIRS" in base_env:
        env["XDG_DATA_DIRS"] = base_env["XDG_DATA_DIRS"]
    else:
        env["XDG_DATA_DIRS"] = "/usr/local/share:/usr/share"
    env["XDG_CURRENT_DESKTOP"] = "XFCE"
    env["GDK_BACKEND"] = "x11"
    env["GSETTINGS_BACKEND"] = "memory"
    env["GTK_A11Y"] = "atspi"
    env["WEBKIT_DISABLE_DMABUF_RENDERER"] = "1"
    env["LIBGL_ALWAYS_SOFTWARE"] = "1"
    env["GALLIUM_DRIVER"] = "llvmpipe"
    env["MESA_LOADER_DRIVER_OVERRIDE"] = "llvmpipe"
    lvp_icd = find_lavapipe_icd()
    if lvp_icd is not None:
        env["VK_ICD_FILENAMES"] = str(lvp_icd)
        env["VK_DRIVER_FILES"] = str(lvp_icd)
    env.pop("NO_AT_BRIDGE", None)
    return env


def stop_owned_process_group(proc: subprocess.Popen[Any] | None) -> None:
    """Terminate and reap only the process group owned by `proc`."""
    if proc is None:
        return
    if proc.poll() is not None:
        return
    if os.name == "posix":
        try:
            pgid = proc.pid
            os.killpg(pgid, signal.SIGTERM)
        except ProcessLookupError:
            return
        except PermissionError:
            proc.terminate()
        try:
            proc.wait(timeout=CLEANUP_GRACE_SECONDS)
            return
        except subprocess.TimeoutExpired:
            pass
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            return
        except PermissionError:
            proc.kill()
        try:
            proc.wait(timeout=CLEANUP_KILL_WAIT_SECONDS)
        except subprocess.TimeoutExpired:
            pass
    else:
        proc.terminate()
        try:
            proc.wait(timeout=CLEANUP_GRACE_SECONDS)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=CLEANUP_KILL_WAIT_SECONDS)


class AtspiAdapter:
    """Minimal uniform wrapper over either gi Atspi 2.0 or pyatspi."""

    def __init__(self, binding: str = "auto") -> None:
        self.kind = ""
        self._atspi: Any = None
        self._glib: Any = None
        self._gio: Any = None
        self._pyatspi: Any = None
        self._states: dict[str, Any] = {}
        self.recoverable_errors: tuple[type[BaseException], ...] = (
            LookupError,
            NotImplementedError,
        )
        if binding in ("auto", "gi"):
            if self._try_load_gi():
                return
            if binding == "gi":
                raise SmokeError("gi Atspi 2.0 bindings are not available.")
        if binding in ("auto", "pyatspi"):
            if self._try_load_pyatspi():
                return
            if binding == "pyatspi":
                raise SmokeError("pyatspi bindings are not available.")
        raise SmokeError("Neither gi Atspi 2.0 nor pyatspi is installed.")

    def _try_load_gi(self) -> bool:
        try:
            import gi

            gi.require_version("Atspi", "2.0")
            from gi.repository import Atspi, GLib
        except (ImportError, ValueError):
            return False
        self.kind = "gi-atspi"
        self._atspi = Atspi
        self._glib = GLib
        try:
            from gi.repository import Gio

            self._gio = Gio
        except ImportError:
            self._gio = None
        self._states = {
            "enabled": Atspi.StateType.ENABLED,
            "sensitive": Atspi.StateType.SENSITIVE,
            "focused": Atspi.StateType.FOCUSED,
            "selected": Atspi.StateType.SELECTED,
        }
        self.recoverable_errors = (GLib.Error, LookupError, NotImplementedError)
        Atspi.init()
        return True

    def _try_load_pyatspi(self) -> bool:
        try:
            import pyatspi
        except ImportError:
            return False
        self.kind = "pyatspi"
        self._pyatspi = pyatspi
        self._states = {
            "enabled": pyatspi.STATE_ENABLED,
            "sensitive": pyatspi.STATE_SENSITIVE,
            "focused": pyatspi.STATE_FOCUSED,
            "selected": pyatspi.STATE_SELECTED,
        }
        errors: list[type[BaseException]] = [
            LookupError,
            NotImplementedError,
            RuntimeError,
        ]
        try:
            from gi.repository import GLib

            self._glib = GLib
            errors.append(GLib.Error)
        except ImportError:
            self._glib = None
        try:
            from gi.repository import Gio

            self._gio = Gio
        except ImportError:
            self._gio = None
        self.recoverable_errors = tuple(errors)
        return True

    def enable_a11y_bus(self) -> None:
        if os.environ.get("AT_SPI_BUS_ADDRESS") or self._gio is None or self._glib is None:
            return
        try:
            bus = self._gio.bus_get_sync(self._gio.BusType.SESSION, None)
            bus.call_sync(
                "org.a11y.Bus",
                "/org/a11y/bus",
                "org.freedesktop.DBus.Properties",
                "Set",
                self._glib.Variant(
                    "(ssv)",
                    ("org.a11y.Status", "IsEnabled", self._glib.Variant("b", True)),
                ),
                self._glib.VariantType.new("()"),
                self._gio.DBusCallFlags.NONE,
                5000,
                None,
            )
        except self.recoverable_errors as exc:
            print(
                f"note: could not toggle org.a11y.Status.IsEnabled ({exc}); continuing.",
                file=sys.stderr,
            )

    def pump_events(self, limit: int = 50) -> None:
        if self._glib is None:
            return
        context = self._glib.MainContext.default()
        for _ in range(limit):
            if not context.pending():
                break
            context.iteration(False)

    def desktop(self) -> Any:
        if self.kind == "gi-atspi":
            return self._atspi.get_desktop(0)
        return self._pyatspi.Registry.getDesktop(0)

    def child_count(self, node: Any) -> int:
        if self.kind == "gi-atspi":
            return int(node.get_child_count())
        return int(node.childCount)

    def child_at(self, node: Any, index: int) -> Any:
        if self.kind == "gi-atspi":
            return node.get_child_at_index(index)
        return node.getChildAtIndex(index)

    def role_name(self, node: Any) -> str:
        if self.kind == "gi-atspi":
            return str(node.get_role_name() or "")
        return str(node.getRoleName() or "")

    def name(self, node: Any) -> str:
        if self.kind == "gi-atspi":
            return str(node.get_name() or "")
        return str(node.name or "")

    def clear_cache(self, node: Any) -> None:
        try:
            if self.kind == "gi-atspi":
                node.clear_cache()
            else:
                node.clearCache()
        except (AttributeError, *self.recoverable_errors):
            pass

    def process_id(self, node: Any) -> int:
        try:
            pid = int(node.get_process_id())
            if pid > 0:
                return pid
        except (AttributeError, *self.recoverable_errors):
            pass
        if self.kind == "pyatspi":
            try:
                app = node.getApplication()
                if app is not None:
                    return int(app.get_process_id())
            except (AttributeError, *self.recoverable_errors):
                pass
        return -1

    def has_state(self, node: Any, state_key: str) -> bool:
        self.clear_cache(node)
        state = self._states[state_key]
        if self.kind == "gi-atspi":
            state_set = node.get_state_set()
        else:
            state_set = node.getState()
        return bool(state_set is not None and state_set.contains(state))

    def attributes(self, node: Any) -> dict[str, str]:
        try:
            raw = node.get_attributes() if self.kind == "gi-atspi" else node.getAttributes()
        except (AttributeError, *self.recoverable_errors):
            return {}
        if isinstance(raw, dict):
            return {str(k): str(v) for k, v in raw.items()}
        parsed: dict[str, str] = {}
        if raw is not None:
            for item in raw:
                if isinstance(item, str) and ":" in item:
                    key, value = item.split(":", 1)
                    parsed[key] = value
        return parsed

    def grab_focus(self, node: Any) -> bool:
        try:
            if self.kind == "gi-atspi":
                component = node.get_component_iface()
                return bool(component is not None and component.grab_focus())
            component = node.queryComponent()
            return bool(component.grabFocus())
        except (AttributeError, *self.recoverable_errors):
            return False

    def do_action(self, node: Any, index: int = 0) -> bool:
        try:
            if self.kind == "gi-atspi":
                action = node.get_action_iface()
                return bool(
                    action is not None
                    and action.get_n_actions() > index
                    and action.do_action(index)
                )
            action = node.queryAction()
            return bool(action.nActions > index and action.doAction(index))
        except (AttributeError, *self.recoverable_errors):
            return False


def iter_descendants(
    backend: Any,
    root: Any,
    *,
    max_nodes: int = MAX_TREE_NODES,
    max_depth: int = MAX_TREE_DEPTH,
) -> Iterator[Any]:
    """Bounded depth-first traversal protecting against cycles or runaway trees."""
    stack: list[tuple[Any, int]] = [(root, 0)]
    seen = 0
    while stack and seen < max_nodes:
        node, depth = stack.pop()
        if node is None:
            continue
        seen += 1
        yield node
        if depth >= max_depth:
            continue
        try:
            count = backend.child_count(node)
        except backend.recoverable_errors:
            continue
        for index in range(min(count, max_nodes) - 1, -1, -1):
            try:
                child = backend.child_at(node, index)
            except backend.recoverable_errors:
                continue
            if child is not None:
                stack.append((child, depth + 1))


def find_app_frame(backend: Any, app_pid: int) -> Any | None:
    """Locate the `Carbon Desktop` frame belonging to `app_pid`."""
    desktop = backend.desktop()
    if desktop is None:
        return None
    fallback: Any | None = None
    saw_positive_pid = False
    for node in iter_descendants(backend, desktop, max_nodes=256, max_depth=3):
        try:
            role = backend.role_name(node).strip().lower()
            name = normalize_label(backend.name(node))
        except backend.recoverable_errors:
            continue
        if role != "frame" or name != APP_TITLE:
            continue
        pid = backend.process_id(node)
        if pid > 0:
            saw_positive_pid = True
            if pid == app_pid:
                return node
        elif fallback is None:
            fallback = node
    if not saw_positive_pid:
        return fallback
    return None


def find_all_instances_list(backend: Any, frame: Any) -> Any | None:
    for node in iter_descendants(backend, frame):
        try:
            role = backend.role_name(node)
            name = backend.name(node)
        except backend.recoverable_errors:
            continue
        if is_all_instances_list(role, name):
            return node
    return None


def pick_seeded_row(backend: Any, list_node: Any, expected_name: str) -> Any | None:
    """Find a seeded row inside `list_node`, preferring enabled actionable controls."""
    container_enabled: Any | None = None
    fallback: Any | None = None
    for node in iter_descendants(backend, list_node, max_nodes=1200, max_depth=8):
        try:
            role = backend.role_name(node).strip().lower()
            name = backend.name(node)
        except backend.recoverable_errors:
            continue
        if not is_seeded_row_match(role, name, expected_name):
            continue
        enabled = False
        try:
            enabled = backend.has_state(node, "enabled")
        except backend.recoverable_errors:
            enabled = False
        if enabled and role in ACTIONABLE_ROW_ROLES:
            return node
        if enabled and role in CONTAINER_ROW_ROLES and container_enabled is None:
            container_enabled = node
        elif fallback is None:
            fallback = node
    return container_enabled or fallback


def has_heading(backend: Any, frame: Any, expected_name: str) -> bool:
    target = normalize_label(expected_name).lower()
    for node in iter_descendants(backend, frame):
        try:
            role = backend.role_name(node).strip().lower()
            name = normalize_label(backend.name(node)).lower()
        except backend.recoverable_errors:
            continue
        if role == "heading" and name == target:
            return True
    return False


def wait_until(
    predicate: Callable[[], Any],
    *,
    app: subprocess.Popen[Any],
    backend: Any,
    deadline: float,
    description: str,
) -> Any:
    while time.monotonic() < deadline:
        if app.poll() is not None:
            raise SmokeError(
                f"Tauri executable exited early with code {app.returncode} while waiting for {description}."
            )
        try:
            backend.pump_events()
            result = predicate()
            if result:
                return result
        except backend.recoverable_errors:
            pass
        time.sleep(POLL_INTERVAL_SECONDS)
    raise SmokeError(f"Timed out waiting for {description}.")


def run_smoke_inside_session(
    *,
    executable: Path,
    private_dir: Path,
    binding: str,
    timeout: float,
    ready_timeout: float,
    start_openbox: bool,
) -> int:
    overall_deadline = time.monotonic() + timeout
    openbox_proc: subprocess.Popen[Any] | None = None
    app_proc: subprocess.Popen[Any] | None = None
    log_path = private_dir / "tauri-app.log"
    log_handle = None
    try:
        if start_openbox:
            openbox_bin = shutil.which("openbox")
            if not openbox_bin:
                raise SmokeError("openbox is required for the isolated virtual display.")
            openbox_proc = subprocess.Popen(
                [openbox_bin, "--sm-disable"],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            time.sleep(OPENBOX_STARTUP_SECONDS)
            if openbox_proc.poll() is not None:
                raise SmokeError(
                    f"openbox exited during startup with code {openbox_proc.returncode}."
                )

        backend = AtspiAdapter(binding)
        backend.enable_a11y_bus()

        child_env = build_isolated_env(
            dict(os.environ),
            private_dir,
            write_a11y_service=False,
            keep_session_vars=True,
        )
        log_handle = log_path.open("w", encoding="utf-8")
        app_proc = subprocess.Popen(
            [str(executable), COMPARISON_FLAG],
            env=child_env,
            stdin=subprocess.DEVNULL,
            stdout=log_handle,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )

        step_deadline = min(overall_deadline, time.monotonic() + ready_timeout)
        frame = wait_until(
            lambda: find_app_frame(backend, app_proc.pid),
            app=app_proc,
            backend=backend,
            deadline=step_deadline,
            description=f"{APP_TITLE!r} AT-SPI frame",
        )

        list_node = wait_until(
            lambda: find_all_instances_list(backend, frame),
            app=app_proc,
            backend=backend,
            deadline=step_deadline,
            description=f"{EXPECTED_LIST_NAME!r} accessible list",
        )

        def find_enabled_primary() -> Any | None:
            current_list = find_all_instances_list(backend, frame)
            if current_list is None:
                return None
            row = pick_seeded_row(backend, current_list, SEEDED_PRIMARY_ROW)
            if row is not None and backend.has_state(row, "enabled"):
                return row
            return None

        primary_row = wait_until(
            find_enabled_primary,
            app=app_proc,
            backend=backend,
            deadline=step_deadline,
            description=f"enabled seeded row {SEEDED_PRIMARY_ROW!r} in {EXPECTED_LIST_NAME!r}",
        )
        try:
            primary_label = normalize_label(backend.name(primary_row)) or SEEDED_PRIMARY_ROW
        except backend.recoverable_errors:
            primary_label = SEEDED_PRIMARY_ROW

        target_name = SEEDED_TARGET_ROW
        try:
            current_list = find_all_instances_list(backend, frame) or list_node
            candidate_row = pick_seeded_row(backend, current_list, SEEDED_TARGET_ROW)
            if candidate_row is not None and backend.has_state(candidate_row, "enabled"):
                target_row = candidate_row
                target_label = normalize_label(backend.name(candidate_row)) or SEEDED_TARGET_ROW
            else:
                target_name = SEEDED_PRIMARY_ROW
                target_row = primary_row
                target_label = primary_label
        except backend.recoverable_errors:
            target_name = SEEDED_PRIMARY_ROW
            target_row = primary_row
            target_label = primary_label

        # Check focus on the enabled seeded row.
        focus_verified = False
        focus_deadline = min(
            overall_deadline, time.monotonic() + ACTION_VERIFY_TIMEOUT_SECONDS
        )
        focus_requested = False
        try:
            fresh_list = find_all_instances_list(backend, frame)
            focus_row = (
                pick_seeded_row(backend, fresh_list, target_name)
                if fresh_list is not None
                else target_row
            )
            focus_requested = focus_row is not None and backend.grab_focus(focus_row)
        except backend.recoverable_errors:
            focus_requested = False
        if focus_requested:
            try:
                def is_target_focused() -> bool:
                    fresh_list = find_all_instances_list(backend, frame)
                    if fresh_list is None:
                        return False
                    row = pick_seeded_row(backend, fresh_list, target_name)
                    return row is not None and backend.has_state(row, "focused")

                wait_until(
                    is_target_focused,
                    app=app_proc,
                    backend=backend,
                    deadline=focus_deadline,
                    description=f"FOCUSED state on {target_name!r}",
                )
                focus_verified = True
            except SmokeError:
                if app_proc.poll() is not None:
                    raise

        # Check selection transition (prefer Review instance 001 so it proves a real change).
        selection_verified = False
        selection_evidence = "none"
        selection_deadline = min(
            overall_deadline, time.monotonic() + ACTION_VERIFY_TIMEOUT_SECONDS
        )
        action_requested = False
        try:
            fresh_list = find_all_instances_list(backend, frame)
            action_row = (
                pick_seeded_row(backend, fresh_list, target_name)
                if fresh_list is not None
                else None
            )
            action_requested = action_row is not None and backend.do_action(action_row, 0)
        except backend.recoverable_errors:
            action_requested = False
        if action_requested:
            try:
                def check_selection() -> str | None:
                    list_now = find_all_instances_list(backend, frame)
                    if list_now is not None:
                        row_now = pick_seeded_row(backend, list_now, target_name)
                        if row_now is not None:
                            if backend.has_state(row_now, "selected"):
                                return "selected-state"
                            attrs = backend.attributes(row_now)
                            if attrs.get("current") == "true":
                                return "aria-current"
                    if has_heading(backend, frame, target_name):
                        return "detail-heading"
                    return None

                selection_evidence = wait_until(
                    check_selection,
                    app=app_proc,
                    backend=backend,
                    deadline=selection_deadline,
                    description=f"selection evidence for {target_name!r}",
                )
                selection_verified = True
            except SmokeError:
                if app_proc.poll() is not None:
                    raise

        if not (focus_verified or selection_verified):
            raise SmokeError(
                f"Neither focus nor selection could be verified on seeded row {target_name!r}."
            )

        print("PASS Tauri Linux AT-SPI smoke")
        print(f"binding: {backend.kind}")
        print(f"window: {APP_TITLE}")
        print(f"list: {EXPECTED_LIST_NAME}")
        print(f"seeded_row: {primary_label} (enabled=true)")
        print(f"target_row: {target_label} (enabled=true)")
        print(f"focus_verified: {str(focus_verified).lower()}")
        print(
            f"selection_verified: {str(selection_verified).lower()} ({selection_evidence})"
        )
        print(
            "scope: virtual-display AT-SPI tree smoke only; not screen-reader speech, "
            "native desktop, GPU, account, or gameplay evidence."
        )
        return 0
    except SmokeError as exc:
        print(f"FAIL Tauri Linux AT-SPI smoke: {exc}", file=sys.stderr)
        if log_path.is_file():
            tail = sanitized_log_tail(log_path, extra_paths=(str(private_dir),))
            print("--- sanitized app log tail ---", file=sys.stderr)
            print(tail, file=sys.stderr)
        return 1
    finally:
        stop_owned_process_group(app_proc)
        if log_handle is not None:
            log_handle.close()
        stop_owned_process_group(openbox_proc)


def run_in_virtual_display(
    *,
    executable: Path,
    binding: str,
    timeout: float,
    ready_timeout: float,
) -> int:
    xvfb_run = shutil.which("xvfb-run")
    dbus_run_session = shutil.which("dbus-run-session")
    missing = [
        name
        for name, found in (
            ("xvfb-run", xvfb_run),
            ("dbus-run-session", dbus_run_session),
            ("openbox", shutil.which("openbox")),
        )
        if not found
    ]
    if missing:
        raise SmokeError(
            f"Missing required virtual-display tooling: {', '.join(missing)}. "
            "Install the Desktop CI Linux x64 accessibility runtime or pass --existing-session."
        )

    with tempfile.TemporaryDirectory(prefix="carbon-tauri-atspi-") as raw_dir:
        private_dir = Path(raw_dir)
        env = build_isolated_env(
            dict(os.environ),
            private_dir,
            write_a11y_service=True,
            keep_session_vars=False,
        )
        cmd = [
            str(xvfb_run),
            "-a",
            "-s",
            "-screen 0 1280x900x24 -nolisten tcp -noreset",
            str(dbus_run_session),
            "--",
            sys.executable,
            str(Path(__file__).resolve()),
            str(executable),
            "--inside-session",
            "--private-dir",
            str(private_dir),
            "--binding",
            binding,
            "--timeout",
            f"{timeout:g}",
            "--ready-timeout",
            f"{ready_timeout:g}",
        ]
        session_proc: subprocess.Popen[Any] | None = None
        try:
            session_proc = subprocess.Popen(
                cmd,
                env=env,
                stdin=subprocess.DEVNULL,
                start_new_session=True,
            )
            return session_proc.wait(timeout=timeout + CLEANUP_GRACE_SECONDS + 5.0)
        except subprocess.TimeoutExpired:
            print(
                f"FAIL Tauri Linux AT-SPI smoke: virtual display session exceeded {timeout:g}s timeout.",
                file=sys.stderr,
            )
            return 124
        finally:
            stop_owned_process_group(session_proc)


def install_termination_handlers() -> None:
    def _handle_signal(signum: int, _frame: Any) -> None:
        raise SystemExit(128 + signum)

    for sig_name in ("SIGTERM", "SIGINT"):
        sig = getattr(signal, sig_name, None)
        if sig is not None:
            signal.signal(sig, _handle_signal)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=(
            "Run a bounded Linux AT-SPI smoke against the actual Tauri "
            "--comparison-review Library on an isolated virtual display."
        )
    )
    parser.add_argument(
        "executable",
        type=Path,
        help="Path to the Tauri Linux executable (launched only with --comparison-review).",
    )
    parser.add_argument(
        "--existing-session",
        action="store_true",
        help="Reuse the caller's X11/D-Bus/AT-SPI session instead of spawning Xvfb/Openbox/dbus-run-session.",
    )
    parser.add_argument(
        "--binding",
        choices=("auto", "gi", "pyatspi"),
        default="auto",
        help="AT-SPI Python binding to use (default: auto, preferring gi Atspi 2.0).",
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=DEFAULT_TIMEOUT_SECONDS,
        help=f"Overall wall-clock timeout in seconds ({MIN_TIMEOUT_SECONDS:g}-{MAX_TIMEOUT_SECONDS:g}, default: {DEFAULT_TIMEOUT_SECONDS:g}).",
    )
    parser.add_argument(
        "--ready-timeout",
        type=float,
        default=DEFAULT_READY_TIMEOUT_SECONDS,
        help=f"Wait timeout for frame/list/row readiness in seconds ({MIN_READY_TIMEOUT_SECONDS:g}-timeout, default: {DEFAULT_READY_TIMEOUT_SECONDS:g}).",
    )
    parser.add_argument("--inside-session", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--private-dir", type=Path, help=argparse.SUPPRESS)
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    install_termination_handlers()
    args = parse_args(argv)
    try:
        timeout = validate_timeout(
            args.timeout, MIN_TIMEOUT_SECONDS, MAX_TIMEOUT_SECONDS, "--timeout"
        )
        ready_timeout = validate_timeout(
            args.ready_timeout, MIN_READY_TIMEOUT_SECONDS, timeout, "--ready-timeout"
        )
        executable = validate_executable(args.executable)
        if not sys.platform.startswith("linux"):
            raise SmokeError(
                f"This AT-SPI smoke script requires Linux (current platform: {sys.platform})."
            )
        if args.inside_session:
            if args.private_dir is None:
                raise SmokeError("Missing internal --private-dir argument.")
            return run_smoke_inside_session(
                executable=executable,
                private_dir=args.private_dir,
                binding=args.binding,
                timeout=timeout,
                ready_timeout=ready_timeout,
                start_openbox=True,
            )
        if args.existing_session:
            with tempfile.TemporaryDirectory(prefix="carbon-tauri-atspi-") as raw_dir:
                return run_smoke_inside_session(
                    executable=executable,
                    private_dir=Path(raw_dir),
                    binding=args.binding,
                    timeout=timeout,
                    ready_timeout=ready_timeout,
                    start_openbox=False,
                )
        return run_in_virtual_display(
            executable=executable,
            binding=args.binding,
            timeout=timeout,
            ready_timeout=ready_timeout,
        )
    except SmokeError as exc:
        print(f"FAIL Tauri Linux AT-SPI smoke: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
