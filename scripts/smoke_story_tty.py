#!/usr/bin/env python3
"""Exercise a fresh Distime project and the Lantern Guild's real TTY reader."""

from __future__ import annotations

import fcntl
import json
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path


SCENE_MARKER = b"Chapter 01/"
TTY_TIMEOUT_SECONDS = 20


def run_cli(binary: Path, cwd: Path, *arguments: str) -> str:
    result = subprocess.run(
        [str(binary), *arguments],
        cwd=cwd,
        check=False,
        capture_output=True,
        text=True,
        timeout=TTY_TIMEOUT_SECONDS,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"distime {' '.join(arguments)} failed ({result.returncode})\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result.stdout


def wait_for_tty_marker(
    master_fd: int, transcript: bytearray, marker: bytes, deadline: float
) -> None:
    while marker not in transcript:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError(
                f"the story did not render expected TTY marker {marker!r}"
            )
        readable, _, _ = select.select([master_fd], [], [], min(0.1, remaining))
        if not readable:
            continue
        try:
            chunk = os.read(master_fd, 65536)
        except OSError:
            chunk = b""
        if not chunk:
            raise RuntimeError(
                f"the TTY closed before rendering expected marker {marker!r}"
            )
        transcript.extend(chunk)


TTY_QUIET_SECONDS = 0.15


def drain_tty_until_quiet(master_fd: int, transcript: bytearray, deadline: float) -> None:
    """Read the complete current frame before sending another key."""
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError("the story terminal did not become idle after rendering")
        readable, _, _ = select.select(
            [master_fd], [], [], min(TTY_QUIET_SECONDS, remaining)
        )
        if not readable:
            return
        try:
            chunk = os.read(master_fd, 65536)
        except OSError:
            chunk = b""
        if not chunk:
            raise RuntimeError("the TTY closed while rendering the story")
        transcript.extend(chunk)


def wait_for_tty_update(
    master_fd: int, transcript: bytearray, previous_length: int, deadline: float
) -> None:
    received_update = False
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            if received_update:
                return
            preview = transcript[-2400:].decode("utf-8", errors="replace")
            raise RuntimeError(
                "the story did not redraw after a key press; "
                f"latest terminal output:\\n{preview}"
            )
        timeout = min(
            TTY_QUIET_SECONDS if received_update else 0.1,
            remaining,
        )
        readable, _, _ = select.select([master_fd], [], [], timeout)
        if not readable:
            if received_update:
                return
            continue
        try:
            chunk = os.read(master_fd, 65536)
        except OSError:
            chunk = b""
        if not chunk:
            raise RuntimeError("the TTY closed while advancing the story")
        transcript.extend(chunk)
        received_update = len(transcript) > previous_length


def advance_first_story_choice(
    master_fd: int, transcript: bytearray, deadline: float
) -> None:
    """Advance the opening beats, confirm the first choice, and wait for scene two."""
    reveal_choices = b"Enter reveal choices"
    confirm_choice = b"Enter confirm"
    next_scene = b"Scene 2/"

    # Seeing the chapter heading does not guarantee that Ratatui has finished
    # flushing its initial frame. Drain it before the first synthetic key.
    drain_tty_until_quiet(master_fd, transcript, deadline)

    while reveal_choices not in transcript:
        previous_length = len(transcript)
        os.write(master_fd, b"\r")
        wait_for_tty_update(master_fd, transcript, previous_length, deadline)

    os.write(master_fd, b"\r")
    wait_for_tty_marker(master_fd, transcript, confirm_choice, deadline)
    os.write(master_fd, b"\r")
    wait_for_tty_marker(master_fd, transcript, next_scene, deadline)
    os.write(master_fd, b"q")


def run_story_in_tty(
    binary: Path, project: Path, *arguments: str, advance_first_choice: bool = False
) -> str:
    """Run the story in a PTY, optionally making the opening choice before leaving."""
    trace_file = project / ".story-tty-trace.log"
    trace_file.unlink(missing_ok=True)
    child_pid, master_fd = pty.fork()
    if child_pid == 0:
        os.chdir(project)
        environment = os.environ.copy()
        environment.setdefault("TERM", "xterm-256color")
        if advance_first_choice:
            environment["DISTIME_TTY_TRACE_FILE"] = str(trace_file)
        os.execve(str(binary), [str(binary), *arguments], environment)

    transcript = bytearray()
    sent_quit = False
    child_status: int | None = None
    deadline = time.monotonic() + TTY_TIMEOUT_SECONDS

    try:
        fcntl.ioctl(master_fd, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 100, 0, 0))
        while child_status is None:
            readable, _, _ = select.select([master_fd], [], [], 0.1)
            if readable:
                try:
                    chunk = os.read(master_fd, 65536)
                except OSError:
                    chunk = b""
                if chunk:
                    transcript.extend(chunk)
                    if not sent_quit and SCENE_MARKER in transcript:
                        if advance_first_choice:
                            advance_first_story_choice(master_fd, transcript, deadline)
                        else:
                            os.write(master_fd, b"q")
                        sent_quit = True

            waited_pid, status = os.waitpid(child_pid, os.WNOHANG)
            if waited_pid == child_pid:
                child_status = status
                break

            if time.monotonic() >= deadline:
                os.kill(child_pid, signal.SIGKILL)
                _, child_status = os.waitpid(child_pid, 0)
                raise RuntimeError(
                    "the story did not render and exit within "
                    f"{TTY_TIMEOUT_SECONDS} seconds; captured {len(transcript)} bytes"
                )

        return_code = os.waitstatus_to_exitcode(child_status)
        rendered = SCENE_MARKER in transcript
        if not rendered:
            preview = transcript.decode("utf-8", errors="replace")[-4000:]
            raise RuntimeError(
                "the story did not render its first scene in a TTY; "
                f"captured output:\n{preview}"
            )
        if not sent_quit:
            raise RuntimeError("the TTY smoke test did not send the quit key")
        if return_code != 0:
            preview = transcript.decode("utf-8", errors="replace")[-4000:]
            raise RuntimeError(
                f"the interactive story exited with {return_code}; output:\n{preview}"
            )
        return transcript.decode("utf-8", errors="replace")
    except RuntimeError as error:
        if advance_first_choice and trace_file.is_file():
            trace = trace_file.read_text(encoding="utf-8", errors="replace")
            raise RuntimeError(f"{error}\\nStory page state trace:\\n{trace}") from error
        raise
    finally:
        if child_status is None:
            try:
                os.kill(child_pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                os.waitpid(child_pid, 0)
            except ChildProcessError:
                pass
        os.close(master_fd)


def main() -> int:
    if os.name != "posix":
        raise RuntimeError("the interactive story smoke test requires a POSIX pseudo-terminal")
    if len(sys.argv) != 2:
        raise RuntimeError("usage: smoke_story_tty.py /absolute/path/to/distime")

    binary = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="distime-story-smoke-") as temporary:
        workspace = Path(temporary)
        run_cli(binary, workspace, "new", "lantern-smoke")
        project = workspace / "lantern-smoke"
        if not (project / "commands/hello.surql").is_file():
            raise RuntimeError("distime new did not produce the expected fresh project")

        run_story_in_tty(
            binary, project, "story", "begin", "--name", "Ada", advance_first_choice=True
        )

        story_dir = project / ".distime" / "story"
        active_pointer_path = story_dir / "active.json"
        if not active_pointer_path.is_file():
            raise RuntimeError("starting the story did not persist .distime/story/active.json")
        active_pointer = json.loads(active_pointer_path.read_text(encoding="utf-8"))
        run_id = active_pointer.get("run_id")
        if not isinstance(run_id, str) or not run_id:
            raise RuntimeError("the active story pointer does not contain a run ID")

        save_path = story_dir / "runs" / f"{run_id}.json"
        if not save_path.is_file():
            raise RuntimeError("the active story run was not persisted")
        saved_state = json.loads(save_path.read_text(encoding="utf-8"))
        if saved_state.get("player_name") != "Ada":
            raise RuntimeError("the persisted story save lost the supplied player name")
        if saved_state.get("current_scene") != "the-guild-hall":
            raise RuntimeError("the opening TTY choice did not advance to the Guild hall")
        if saved_state.get("decisions", {}).get("the-old-road") != "walk-to-the-hall":
            raise RuntimeError("the opening TTY choice was not recorded in the story save")
        if saved_state.get("flags", {}).get("met_mira") is not True:
            raise RuntimeError("the opening choice effect was not persisted")

        status_output = run_cli(binary, project, "story", "status", "--json")
        status = json.loads(status_output)
        if status.get("run_id") != run_id or status.get("player_name") != "Ada":
            raise RuntimeError("distime story status did not read back the persisted run")

        run_story_in_tty(binary, project, "story", "resume")
        resumed_status = json.loads(run_cli(binary, project, "story", "status", "--json"))
        if resumed_status.get("run_id") != run_id:
            raise RuntimeError("resuming the story unexpectedly created or switched runs")

        run_cli(binary, project, "story", "validate")
        if (story_dir / "campaigns").exists():
            raise RuntimeError("the fresh project unexpectedly received a story content copy")

    print("Fresh-project Lantern Guild TTY smoke test passed.")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:  # The exception text is the CI diagnostic.
        print(f"story TTY smoke test failed: {error}", file=sys.stderr)
        raise SystemExit(1)
