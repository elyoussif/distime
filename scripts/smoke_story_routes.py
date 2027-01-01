#!/usr/bin/env python3
"""Play every Lantern Guild ending through Distime's real Ratatui story reader."""

from __future__ import annotations

import json
import os
import pty
import re
import select
import signal
import struct
from collections import deque
import subprocess
import sys
import termios
import time
from pathlib import Path
from typing import Any


TIMEOUT_SECONDS = 180
ENDINGS = (
    "the-false-alarm",
    "the-quiet-ending",
    "the-festival-with-blind-spots",
    "the-open-chronicle-ending",
    "the-quiet-archive-ending",
    "the-many-lamps-ending",
)
SCENE_RE = re.compile(r'^:::scene\s+id=([^\s]+).*?title="([^"]+)"', re.MULTILINE)
CHOICE_RE = re.compile(r"^:::choice\s+id=([^\s]+)\s+target=([^\s]+)(.*)$", re.MULTILINE)
OBJECTIVE_RE = re.compile(r"^:::objective\s+id=([^\s]+)", re.MULTILINE)
WHEN_RE = re.compile(r"\bwhen=([a-zA-Z0-9_-]+):(true|false)\b")
EFFECT_RE = re.compile(r"\beffect=set_flag:([a-zA-Z0-9_-]+):(true|false)\b")
BEATS_RE = re.compile(r"beats=(\d+)/(\d+);")
CHOICES_RE = re.compile(r"choices_revealed=(true|false);")
SELECTED_RE = re.compile(r"selected=(\d+);")


def run_cli(binary: Path, project: Path, *arguments: str) -> str:
    result = subprocess.run(
        [str(binary), *arguments],
        cwd=project,
        check=False,
        capture_output=True,
        text=True,
        timeout=TIMEOUT_SECONDS,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"distime {' '.join(arguments)} failed ({result.returncode})\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result.stdout


def status(binary: Path, project: Path) -> dict[str, Any]:
    try:
        value = json.loads(run_cli(binary, project, "story", "status", "--json"))
    except json.JSONDecodeError as error:
        raise RuntimeError(f"story status did not return JSON: {error}") from error
    if not isinstance(value, dict):
        raise RuntimeError("story status returned a non-object JSON value")
    return value


def parse_chapters(directory: Path) -> dict[str, dict[str, Any]]:
    files = sorted(directory.glob("[0-9][0-9]-*.md"))
    if len(files) != 14:
        raise RuntimeError(f"expected 14 bundled chapters, found {len(files)}")

    scenes: dict[str, dict[str, Any]] = {}
    for path in files:
        source = path.read_text(encoding="utf-8")
        matches = list(SCENE_RE.finditer(source))
        for index, match in enumerate(matches):
            end = matches[index + 1].start() if index + 1 < len(matches) else len(source)
            block = source[match.start() : end]
            scene_id, title = match.group(1), match.group(2)
            choices = []
            for choice_match in CHOICE_RE.finditer(block):
                metadata = choice_match.group(3)
                when = WHEN_RE.search(metadata)
                effect = EFFECT_RE.search(metadata)
                choices.append(
                    {
                        "id": choice_match.group(1),
                        "target": choice_match.group(2),
                        "when": (
                            {
                                "flag": when.group(1),
                                "value": when.group(2) == "true",
                            }
                            if when
                            else None
                        ),
                        "effect": (
                            {
                                "flag": effect.group(1),
                                "value": effect.group(2) == "true",
                            }
                            if effect
                            else None
                        ),
                    }
                )
            objective = OBJECTIVE_RE.search(block)
            if scene_id in scenes:
                raise RuntimeError(f"duplicate bundled scene '{scene_id}'")
            header_end = source.find("\n", match.start())
            header = source[match.start() : header_end if header_end >= 0 else len(source)]
            scenes[scene_id] = {
                "title": title,
                "ending": bool(re.search(r"\bending=true\b", header)),
                "objective": objective.group(1) if objective else None,
                "choices": choices,
            }

    if len(scenes) != 59:
        raise RuntimeError(f"expected 59 bundled scenes, found {len(scenes)}")
    return scenes


def witness_steps(report: dict[str, Any], witness: dict[str, Any]) -> list[dict[str, Any]]:
    nodes = report.get("witness_nodes")
    if not isinstance(nodes, list):
        raise RuntimeError("simulation report is missing its witness-node arena")
    cursor = witness.get("node_id")
    reversed_steps: list[dict[str, Any]] = []
    visited: set[int] = set()
    while cursor is not None:
        if not isinstance(cursor, int) or cursor < 0 or cursor >= len(nodes):
            raise RuntimeError(f"witness references invalid path node {cursor!r}")
        if cursor in visited:
            raise RuntimeError("witness contains a cycle")
        visited.add(cursor)
        node = nodes[cursor]
        if node.get("step") is not None:
            reversed_steps.append(node["step"])
        cursor = node.get("parent_node")
    result = list(reversed(reversed_steps))
    if len(result) != witness.get("transitions"):
        raise RuntimeError("witness path length does not match its transition count")
    return result


class StoryTty:
    def __init__(self, binary: Path, project: Path, arguments: tuple[str, ...]):
        self.trace_path = project / ".story-route-trace.log"
        self.trace_path.unlink(missing_ok=True)
        self.pid: int | None = None
        self.fd: int | None = None
        self.exit_code: int | None = None
        self.line_cursor = 0
        self.deadline = time.monotonic() + TIMEOUT_SECONDS
        self.transcript = bytearray()

        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(project)
            environment = os.environ.copy()
            environment.setdefault("TERM", "xterm-256color")
            environment["DISTIME_TTY_TRACE_FILE"] = str(self.trace_path)
            os.execve(str(binary), [str(binary), *arguments], environment)
        self.pid, self.fd = pid, fd
        import fcntl

        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 120, 0, 0))

    def _trace_lines(self) -> list[str]:
        try:
            raw = self.trace_path.read_text(encoding="utf-8", errors="replace")
        except FileNotFoundError:
            return []

        # trace_progress writes formatted records directly to an append-only
        # file. A reader can observe the final record between individual
        # writes, so ignore an unterminated tail until its newline is present.
        lines = raw.splitlines()
        if raw and not raw.endswith(("\\n", "\\r")):
            lines.pop()
        return lines

    def _poll(self) -> bool:
        if self.pid is None:
            return True
        pid, result = os.waitpid(self.pid, os.WNOHANG)
        if pid == self.pid:
            self.exit_code = os.waitstatus_to_exitcode(result)
            self.pid = None
            return True
        return False

    def _drain(self, timeout: float = 0.02) -> None:
        if self.fd is None:
            return
        readable, _, _ = select.select([self.fd], [], [], timeout)
        if readable:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            if data:
                self.transcript.extend(data)

    def wait_trace(self, predicate, description: str) -> str:
        # Bound each wait, not the whole route. A complete story walkthrough
        # intentionally performs many CLI/database operations between TTY keys.
        deadline = time.monotonic() + TIMEOUT_SECONDS
        while True:
            lines = self._trace_lines()
            for index in range(self.line_cursor, len(lines)):
                line = lines[index]
                if predicate(line):
                    self.line_cursor = index + 1
                    self._drain(0.08)
                    return line
            if self._poll():
                raise RuntimeError(
                    f"story TTY exited before {description} (code {self.exit_code})\n"
                    + "\n".join(lines[-30:])
                )
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise RuntimeError(
                    f"timed out waiting for {description}\n" + "\n".join(lines[-30:])
                )
            self._drain(min(0.03, remaining))

    def wait_ready(self, scene: dict[str, Any]) -> None:
        title = scene["title"]
        self.wait_trace(
            lambda line: line.startswith("ready:") and f"scene={title};" in line,
            f"scene '{title}' to render",
        )

    def key(self, payload: bytes, name: str) -> str:
        if self.fd is None or self.pid is None:
            raise RuntimeError("cannot send a key to a stopped story reader")
        os.write(self.fd, payload)
        return self.wait_trace(
            lambda line: line.startswith(f"after: key={name};"),
            f"the story reader to process {name}",
        )

    def leave(self) -> None:
        if self.fd is not None and self.pid is not None:
            os.write(self.fd, b"q")
        self.wait_exit("the player to leave the current scene")

    def wait_exit(self, description: str) -> None:
        deadline = time.monotonic() + TIMEOUT_SECONDS
        while not self._poll():
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                self.kill()
                raise RuntimeError(f"timed out waiting for {description}")
            self._drain(min(0.03, remaining))
        self._drain(0.08)
        if self.exit_code != 0:
            tail = self.transcript.decode("utf-8", errors="replace")[-4000:]
            raise RuntimeError(
                f"story TTY exited with code {self.exit_code} while waiting for {description}\n{tail}"
            )
        self.close()

    def kill(self) -> None:
        if self.pid is not None:
            try:
                os.kill(self.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                _, result = os.waitpid(self.pid, 0)
                self.exit_code = os.waitstatus_to_exitcode(result)
            except ChildProcessError:
                pass
            self.pid = None
        self.close()

    def close(self) -> None:
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None
        self.trace_path.unlink(missing_ok=True)


def progress(reader: StoryTty) -> tuple[int, int, bool]:
    # Scene titles are authored Markdown strings. A newline in a title splits
    # the trace record across physical lines, so read the trailing record
    # fragments together instead of assuming all fields occupy one line.
    lines = reader._trace_lines()
    for line in reversed(lines[-8:]):
        beats = BEATS_RE.search(line)
        choices = CHOICES_RE.search(line)
        if beats and choices:
            return int(beats.group(1)), int(beats.group(2)), choices.group(1) == "true"
    tail = "\\n".join(lines[-12:])
    raise RuntimeError(f"story reader trace is missing progress fields; trace tail:\\n{tail}")


def reveal_all_beats(reader: StoryTty, scene: dict[str, Any]) -> bool:
    reader.wait_ready(scene)
    visible, total, choices_revealed = progress(reader)
    while visible < total:
        reader.key(b"\r", "Enter")
        visible, total, choices_revealed = progress(reader)
    return choices_revealed


def available_choices(scene: dict[str, Any], flags: dict[str, bool]) -> list[dict[str, Any]]:
    available = []
    for choice in scene["choices"]:
        condition = choice["when"]
        if condition is None or flags.get(condition["flag"], False) == condition["value"]:
            available.append(choice)
    return available


def apply_effect(flags: dict[str, bool], choice: dict[str, Any]) -> None:
    effect = choice["effect"]
    if effect is not None:
        flags[effect["flag"]] = effect["value"]


def flags_after_steps(
    scenes: dict[str, dict[str, Any]], steps: list[dict[str, Any]]
) -> dict[str, bool]:
    flags: dict[str, bool] = {}
    for step in steps:
        scene = scenes[step["from_scene"]]
        choices = available_choices(scene, flags)
        choice = next((item for item in choices if item["id"] == step["choice_id"]), None)
        if choice is None or choice["target"] != step["to_scene"]:
            raise RuntimeError(
                f"simulation witness contains an unavailable or mismatched choice: {step}"
            )
        apply_effect(flags, choice)
    return flags


def route_to_ending(
    scenes: dict[str, dict[str, Any]], start_scene: str, start_flags: dict[str, bool]
) -> tuple[list[dict[str, Any]], str]:
    pending = deque([(start_scene, dict(start_flags), [])])
    seen = {(start_scene, tuple(sorted(key for key, value in start_flags.items() if value)))}
    while pending:
        scene_id, flags, path = pending.popleft()
        scene = scenes[scene_id]
        if scene["ending"]:
            return path, scene_id
        for choice in available_choices(scene, flags):
            next_flags = dict(flags)
            apply_effect(next_flags, choice)
            next_scene = choice["target"]
            state_key = (
                next_scene,
                tuple(sorted(key for key, value in next_flags.items() if value)),
            )
            if state_key in seen:
                continue
            seen.add(state_key)
            next_path = path + [
                {
                    "from_scene": scene_id,
                    "choice_id": choice["id"],
                    "to_scene": next_scene,
                }
            ]
            pending.append((next_scene, next_flags, next_path))
    raise RuntimeError(f"no ending is reachable from scene '{start_scene}' with its recorded flags")


def compare_status(
    actual: dict[str, Any],
    scene_id: str,
    flags: dict[str, bool],
    decisions: dict[str, str],
    visited: set[str],
    completed_objectives: set[str],
) -> None:
    if actual.get("current_scene") != scene_id:
        raise RuntimeError(
            f"expected saved scene '{scene_id}', got {actual.get('current_scene')!r}"
        )
    if actual.get("flags", {}) != flags:
        raise RuntimeError(f"saved flags mismatch: {actual.get('flags')} != {flags}")
    if actual.get("decisions", {}) != decisions:
        raise RuntimeError("saved decisions do not match the route being played")
    if set(actual.get("visited_scenes", [])) != visited:
        raise RuntimeError("saved visited-scene history does not match the route being played")
    if set(actual.get("completed_objectives", [])) != completed_objectives:
        raise RuntimeError("saved objective checkpoints do not match successful verifications")


def play_ending(
    binary: Path,
    project: Path,
    scenes: dict[str, dict[str, Any]],
    steps: list[dict[str, Any]],
    ending_id: str,
    new_run: bool,
    previous_saves: dict[Path, bytes],
) -> dict[str, Any]:
    if not steps:
        raise RuntimeError(f"ending '{ending_id}' has an empty route")
    start_scene = steps[0]["from_scene"]
    reader = StoryTty(
        binary,
        project,
        ("story", "begin", "--name", "Ada") if new_run
        else ("story", "replay", "--name", "Ada"),
    )

    flags: dict[str, bool] = {}
    decisions: dict[str, str] = {}
    visited = {start_scene}
    completed_objectives: set[str] = set()
    current_scene = start_scene

    try:
        for step in steps:
            if step["from_scene"] != current_scene:
                raise RuntimeError(
                    f"witness for '{ending_id}' jumps from '{current_scene}' to '{step['from_scene']}'"
                )
            scene = scenes[current_scene]
            # The first status request must wait until `story begin` has
            # created the active run. Waiting for the rendered scene is also
            # the same synchronization point used for every later scene.
            choices_revealed = reveal_all_beats(reader, scene)
            current = status(binary, project)
            compare_status(current, current_scene, flags, decisions, visited, completed_objectives)

            objective_id = scene["objective"]
            if objective_id and objective_id not in completed_objectives:
                if not choices_revealed:
                    reader.key(b"\r", "Enter")
                reader.leave()
                run_cli(binary, project, "story", "verify")
                verified = status(binary, project)
                objectives_after = set(verified.get("completed_objectives", []))
                if objective_id not in objectives_after:
                    raise RuntimeError(
                        f"story verify did not persist objective '{objective_id}'"
                    )
                completed_objectives.add(objective_id)
                compare_status(
                    verified, current_scene, flags, decisions, visited, completed_objectives
                )
                reader = StoryTty(binary, project, ("story", "resume"))
                choices_revealed = reveal_all_beats(reader, scene)

            if not choices_revealed:
                reader.key(b"\r", "Enter")

            current = status(binary, project)
            compare_status(current, current_scene, flags, decisions, visited, completed_objectives)
            choice_id = step["choice_id"]
            choices = available_choices(scene, current.get("flags", {}))
            choice_ids = [choice["id"] for choice in choices]
            if choice_id not in choice_ids:
                raise RuntimeError(
                    f"choice '{choice_id}' is not offered in '{current_scene}'; available: {choice_ids}"
                )

            choice_index = choice_ids.index(choice_id)
            for _ in range(choice_index):
                reader.key(b"\x1b[B", "Down")
            confirmed = reader.key(b"\r", "Enter")
            if f"confirmed={choice_id}" not in confirmed:
                raise RuntimeError(
                    f"the TTY confirmed a different choice from '{current_scene}': {confirmed}"
                )

            decisions[current_scene] = choice_id
            selected = next(choice for choice in scene["choices"] if choice["id"] == choice_id)
            apply_effect(flags, selected)
            current_scene = step["to_scene"]
            visited.add(current_scene)

        if current_scene != ending_id:
            raise RuntimeError(f"route did not reach expected ending '{ending_id}'")

        ending = scenes[ending_id]
        reader.wait_ready(ending)
        visible, total, _ = progress(reader)
        while visible < total:
            reader.key(b"\r", "Enter")
            visible, total, _ = progress(reader)
        reader.key(b"\r", "Enter")

        # Every narrative outcome is followed by the same direct creator
        # epilogue. Exercise its actual TTY page on every ending and replay.
        epilogue = {"title": "A Note Before You Go"}
        reveal_all_beats(reader, epilogue)
        reader.wait_trace(
            lambda line: line.startswith("render:")
            and "scene=A Note Before You Go;" in line
            and "proud of you" in line.lower(),
            f"the creator's encouragement to reach the TUI render path after '{ending_id}'",
        )
        reader.key(b"\r", "Enter")
        reader.wait_exit(f"the creator epilogue after '{ending_id}' to finish")

        final_status = status(binary, project)
        compare_status(
            final_status, ending_id, flags, decisions, visited, completed_objectives
        )
        if not final_status.get("completed"):
            raise RuntimeError(f"the CLI did not mark ending '{ending_id}' complete")
        run_id = final_status.get("run_id")
        if not isinstance(run_id, str) or not run_id:
            raise RuntimeError(f"ending '{ending_id}' has no persisted run ID")
        save_path = project / ".distime" / "story" / "runs" / f"{run_id}.json"
        if not save_path.is_file():
            raise RuntimeError(f"completed run '{run_id}' was not saved")
        run_bytes = save_path.read_bytes()
        if save_path in previous_saves and previous_saves[save_path] != run_bytes:
            raise RuntimeError(f"replay modified a previous run for ending '{ending_id}'")
        previous_saves[save_path] = run_bytes
        for earlier_path, earlier_bytes in previous_saves.items():
            if earlier_path != save_path and (
                not earlier_path.is_file() or earlier_path.read_bytes() != earlier_bytes
            ):
                raise RuntimeError(
                    f"replay changed or removed previous save '{earlier_path.name}'"
                )
        return final_status
    except Exception:
        if reader.pid is not None:
            reader.kill()
        raise


def main() -> int:
    if os.name != "posix":
        raise RuntimeError("full story route walkthrough requires a POSIX pseudo-terminal")
    if len(sys.argv) != 4:
        raise RuntimeError(
            "usage: smoke_story_routes.py /path/to/distime /path/to/project /path/to/chapters"
        )

    binary = Path(sys.argv[1]).resolve(strict=True)
    project = Path(sys.argv[2]).resolve(strict=True)
    chapter_dir = Path(sys.argv[3]).resolve(strict=True)
    if not project.is_dir() or not chapter_dir.is_dir():
        raise RuntimeError("project and bundled chapter paths must be directories")

    scenes = parse_chapters(chapter_dir)
    report = json.loads(run_cli(binary, project, "story", "simulate", "--json"))
    endings = {ending["scene_id"]: ending for ending in report["endings"]}
    if set(endings) != set(ENDINGS):
        raise RuntimeError(f"expected six endings, found {sorted(endings)}")
    if len(report["choices"]) != 78:
        raise RuntimeError(f"expected 78 choices, found {len(report['choices'])}")

    previous_saves: dict[Path, bytes] = {}
    covered_choices: set[tuple[str, str]] = set()
    for index, ending_id in enumerate(ENDINGS):
        steps = witness_steps(report, endings[ending_id]["witness"])
        covered_choices.update((step["from_scene"], step["choice_id"]) for step in steps)
        final = play_ending(
            binary,
            project,
            scenes,
            steps,
            ending_id,
            new_run=index == 0,
            previous_saves=previous_saves,
        )
        print(
            f"Played ending {ending_id}: {len(steps)} actual TTY choices, "
            f"{len(final.get('completed_objectives', []))} verified objectives."
        )

    # The six terminal witnesses do not necessarily traverse every authored
    # option. For each remaining choice, replay its deterministic reachable
    # witness, then follow a legal suffix to an ending. This exercises every
    # option through the same TTY and preserves every completed replay.
    for choice in report["choices"]:
        key = (choice["scene_id"], choice["choice_id"])
        if key in covered_choices:
            continue
        witness = choice.get("witness")
        if not isinstance(witness, dict):
            raise RuntimeError(f"authored choice {key} has no reachable simulation witness")
        prefix = witness_steps(report, witness)
        if not prefix or (prefix[-1]["from_scene"], prefix[-1]["choice_id"]) != key:
            raise RuntimeError(f"choice witness does not terminate through the expected choice {key}")
        flags = flags_after_steps(scenes, prefix)
        suffix, ending_id = route_to_ending(scenes, prefix[-1]["to_scene"], flags)
        steps = prefix + suffix
        final = play_ending(
            binary,
            project,
            scenes,
            steps,
            ending_id,
            new_run=False,
            previous_saves=previous_saves,
        )
        # This real playthrough selected every step in the prefix and
        # suffix, not only the witness choice that caused us to create it.
        # Credit the full exercised path to avoid replaying already-covered
        # branches and re-running their project objectives unnecessarily.
        covered_choices.update(
            (step["from_scene"], step["choice_id"]) for step in steps
        )
        print(
            f"Played choice {choice['choice_id']} from {choice['scene_id']} through "
            f"{ending_id}: {len(steps)} actual TTY choices, "
            f"{len(final.get('completed_objectives', []))} verified objectives."
        )

    expected_choices = {(choice["scene_id"], choice["choice_id"]) for choice in report["choices"]}
    if covered_choices != expected_choices:
        missing = sorted(expected_choices - covered_choices)
        raise RuntimeError(f"route walkthrough did not exercise every authored choice: {missing}")

    print(
        f"Lantern Guild route acceptance passed: all six endings and all {len(expected_choices)} "
        "authored choices were selected through the real TTY, with objective verification, "
        "state persistence, and replay preservation."
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"Lantern Guild route acceptance failed: {error}", file=sys.stderr)
        raise SystemExit(1)
