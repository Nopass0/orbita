"""Exercise the two-peer proof on loopback without running guest executables."""
from pathlib import Path
import runpy
import socket
import unittest

scripts = Path(__file__).parent
fixture = runpy.run_path(str(scripts / "elf-fixture.py"))
runner = runpy.run_path(str(scripts / "qemu-elf.py"))


class Network(unittest.TestCase):
    def test_two_live_connections_are_required_before_the_server_answers(self):
        with runner["parallel_server"](0) as port:
            address = ("127.0.0.1", port)
            with socket.create_connection(address, timeout=3) as a, socket.create_connection(
                    address, timeout=3) as b:
                a.sendall(b"A" * 8192)
                a.settimeout(0.05)
                with self.assertRaises(TimeoutError):
                    a.recv(1)
                a.settimeout(3)
                b.sendall(b"B" * 8192)
                with a.makefile("rb") as first, b.makefile("rb") as second:
                    self.assertEqual(first.read(), b"B" * 8192)
                    self.assertEqual(second.read(), b"C" * 8192)

    def test_node_checks_both_bodies_before_the_success_marker(self):
        profiles, commands = fixture["script"]("tcp-parallel")
        self.assertEqual(profiles, ["node"])
        self.assertEqual(commands[0][:2], ["/usr/bin/node", "-e"])
        self.assertIn("net.createConnection", commands[0][2])
        self.assertIn("got!==8192", commands[0][2])
        self.assertIn("++count===2", commands[0][2])
        self.assertIn("[app] parallel TCP verified 16384", runner["REQUIRED"]["tcp-parallel"])
