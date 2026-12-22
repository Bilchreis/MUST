# SPDX-License-Identifier: LGPL-3.0-or-later
"""Start a SEC node in the background and wait until it identifies itself.

Usage: python3 start_node.py <host:port> <equipment_id> <log file> <command>...

Runs the command with its output in the log file and asks the node at <host:port> for its
identification and description. Exits with 0 and leaves the node running once it answers
as <equipment_id>. If the port is in use already, the command ends, or 30 s pass, prints
why and the log, stops the command and exits with 1.
"""

import contextlib
import json
import socket
import subprocess
import sys
import time
from pathlib import Path

TIMEOUT = 30.0
# as in the SECoP specification; the version may be any
IDENTIFICATION = ",SECoP,"


def identify(address, timeout):
    """The equipment_id of the node at `address`, or raises OSError or ValueError."""
    deadline = time.monotonic() + timeout
    with socket.create_connection(address, timeout=timeout) as connection:
        connection.sendall(b"*IDN?\ndescribe\n")
        lines = read_lines(connection, deadline)
        identification = next(lines)
        if IDENTIFICATION not in identification:
            raise ValueError(f"unexpected identification {identification!r}")
        describing = next(lines)
    action, _, data = describing.split(" ", 2)
    if action != "describing":
        raise ValueError(f"unexpected answer to describe: {describing[:200]!r}")
    description = json.loads(data)
    if not isinstance(description, dict) or "equipment_id" not in description:
        raise ValueError(f"no equipment_id in the description: {data[:200]!r}")
    return description["equipment_id"]


def read_lines(connection, deadline):
    """The lines received, all before `deadline`: a socket's timeout is for each read."""
    received = b""
    while True:
        while b"\n" not in received:
            left = deadline - time.monotonic()
            if left <= 0:
                raise TimeoutError("no complete answer in time")
            connection.settimeout(left)
            data = connection.recv(65536)
            if not data:
                raise ConnectionError("the node closed the connection")
            received += data
        line, received = received.split(b"\n", 1)
        yield line.decode()


def wait_until_ready(process, address, equipment_id, timeout=TIMEOUT):
    """Waits until the node of `process` answers; returns None or what went wrong."""
    deadline = time.monotonic() + timeout
    problem = "no attempt made"
    while (left := deadline - time.monotonic()) > 0:
        try:
            found = identify(address, min(left, 5.0))
            if found == equipment_id:
                problem = None
            else:
                problem = f"the node there is {found!r}, not {equipment_id!r}"
        except (OSError, ValueError) as error:
            problem = f"{type(error).__name__}: {error}"
        if process.poll() is not None:
            return f"the node ended with exit code {process.returncode}"
        if problem is None:
            return None
        time.sleep(max(0.0, min(0.1, deadline - time.monotonic())))
    return f"not ready within {timeout:g} s; last attempt: {problem}"


def start(address, equipment_id, log, command, timeout=TIMEOUT):
    """Returns the process of the ready node, or None after printing what went wrong."""
    host, _, port = address.rpartition(":")
    # another node there could answer in place of this one
    with contextlib.suppress(OSError):
        socket.create_connection((host, int(port)), timeout=5).close()
        print(f"error: {address} is in use already")
        return None
    begin = time.monotonic()
    with Path(log).open("w", encoding="utf-8") as out:
        process = subprocess.Popen(
            command,
            stdin=subprocess.DEVNULL,
            stdout=out,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
    try:
        problem = wait_until_ready(process, (host, int(port)), equipment_id, timeout)
    except BaseException:
        process.kill()
        process.wait()
        raise
    if problem is None:
        print(f"{equipment_id} is ready after {time.monotonic() - begin:.1f} s")
        return process
    if process.poll() is None:
        process.kill()
        process.wait()
    print(f"error: {' '.join(command)}: {problem}")
    print(f"--- {log}")
    print(Path(log).read_text(encoding="utf-8", errors="replace"), end="")
    print("---")
    return None


if __name__ == "__main__":
    if len(sys.argv) < 5:
        sys.exit(__doc__)
    sys.exit(0 if start(*sys.argv[1:4], sys.argv[4:]) else 1)
