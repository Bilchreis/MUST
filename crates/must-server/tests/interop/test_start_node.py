# SPDX-License-Identifier: LGPL-3.0-or-later
"""Tests of start_node.py; run with `python3 -m unittest` in this folder."""

import contextlib
import io
import socket
import sys
import tempfile
import time
import unittest
from pathlib import Path

import start_node

# a node that starts to listen after a delay
NODE = """
import socket, sys, time
print("starting", flush=True)
time.sleep(float(sys.argv[2]))
server = socket.create_server(("127.0.0.1", int(sys.argv[1])))
while True:
    connection, _ = server.accept()
    with connection, connection.makefile("rw") as stream:
        for line in stream:
            if line.startswith("*IDN?"):
                stream.write("ISSE,SECoP,V2019-09-16,v1.0\\n")
            else:
                stream.write('describing . {"equipment_id": "test", "modules": {}}\\n')
            stream.flush()
"""

# a node that answers with the text in its second argument, a byte every 50 ms
SLOW_NODE = """
import socket, sys, time
server = socket.create_server(("127.0.0.1", int(sys.argv[1])))
while True:
    connection, _ = server.accept()
    try:
        for byte in ("ISSE,SECoP,V2019-09-16,v1.0\\n" + sys.argv[2]).encode():
            connection.sendall(bytes([byte]))
            time.sleep(float(sys.argv[3]))
    except OSError:
        pass
"""


def free_port():
    with socket.create_server(("127.0.0.1", 0)) as server:
        return server.getsockname()[1]


class StartNode(unittest.TestCase):
    def start(self, script, *args, port=None, equipment_id="test", timeout=10.0):
        """The process or None, what was printed, and how long it took."""
        port = port or free_port()
        command = [sys.executable, "-c", script, str(port), *args]
        printed = io.StringIO()
        begin = time.monotonic()
        with tempfile.TemporaryDirectory() as scratch, contextlib.redirect_stdout(printed):
            log = Path(scratch) / "node.log"
            address = f"127.0.0.1:{port}"
            process = start_node.start(address, equipment_id, log, command, timeout)
        if process:
            self.addCleanup(process.wait)
            self.addCleanup(process.kill)
        return process, printed.getvalue(), time.monotonic() - begin

    def test_delayed_start(self):
        process, printed, seconds = self.start(NODE, "1.5")
        self.assertIsNotNone(process, printed)
        self.assertIsNone(process.poll(), "left running")
        self.assertGreaterEqual(seconds, 1.5)

    def test_early_exit(self):
        script = "import sys; print('no such device'); sys.exit(3)"
        process, printed, seconds = self.start(script)
        self.assertIsNone(process)
        self.assertIn("ended with exit code 3", printed)
        self.assertIn("no such device", printed)
        self.assertLess(seconds, 5)

    def test_never_ready(self):
        process, printed, seconds = self.start(NODE, "60", timeout=1.0)
        self.assertIsNone(process)
        self.assertIn("not ready within 1 s; last attempt: ConnectionRefusedError", printed)
        self.assertIn("starting", printed)
        self.assertLess(seconds, 5)

    def test_wrong_node(self):
        process, printed, _ = self.start(NODE, "0", equipment_id="other", timeout=1.0)
        self.assertIsNone(process)
        self.assertIn("the node there is 'test', not 'other'", printed)

    def test_slow_answer_ends_at_the_deadline(self):
        process, printed, seconds = self.start(SLOW_NODE, "", "0.05", timeout=1.0)
        self.assertIsNone(process)
        self.assertIn("not ready within 1 s; last attempt: TimeoutError", printed)
        self.assertLess(seconds, 1.4)

    def test_description_without_equipment_id(self):
        for description in ("[]", "null", "{}"):
            answer = f"describing . {description}\n"
            process, printed, _ = self.start(SLOW_NODE, answer, "0", timeout=1.0)
            self.assertIsNone(process)
            self.assertIn("no equipment_id in the description", printed)

    def test_port_held_by_an_equal_node(self):
        port = free_port()
        first, printed, _ = self.start(NODE, "0", port=port)
        self.assertIsNotNone(first, printed)
        second, printed, _ = self.start(NODE, "0", port=port)
        self.assertIsNone(second)
        self.assertIn("is in use already", printed)


if __name__ == "__main__":
    unittest.main()
