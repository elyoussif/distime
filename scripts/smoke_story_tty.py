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


SCENE_MARKER = b"Chapter 01/09"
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


def run_story_in_tty(binary: Path, project: Path, *arguments: str) -> str:
    """Run the story in a PTY, wait for its first rendered page, then leave with q."""
    child_pid, master_fd = pty.fork()
    if child_pid == 0:
        os.chdir(project)
        environment = os.environ.copy()
        environment.setdefault("TERM", "xterm-256color")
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
                        # The rendered marker proves TTY detection and the first draw
                        # completed. q now exercises the real crossterm key-event path.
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
    finally:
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

        run_story_in_tty(binary, project, "story", "begin", "--name", "Ada")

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
