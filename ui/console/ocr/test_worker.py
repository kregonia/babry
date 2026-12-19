"""Offline test of the actual worker protocol, with an in-memory OCR backend."""
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest


class Worker(unittest.TestCase):
    def test_warm_reuse_stop_and_oneshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            script = root / "run.py"
            shutil.copyfile(Path(__file__).with_name("run.py"), script)
            (root / "lib").mkdir()
            (root / "model").mkdir()
            (root / "model/eng.traineddata").touch()
            (root / "backend").write_text("CPU")
            (root / "lib/tesserocr.py").write_text("""
from pathlib import Path
class PyTessBaseAPI:
    def __init__(self, **kwargs):
        with open("loads", "a") as out:
            out.write("x")
    def SetImageFile(self, path):
        self.data = Path(path).read_text()
    def Recognize(self):
        pass
    def GetUTF8Text(self):
        return self.data
    def GetTSVText(self, page):
        return ""
""")
            cmd = [sys.executable, "-I", script]
            worker = subprocess.Popen([*cmd, "--serve"])
            try:
                deadline = time.monotonic() + 5
                while not (root / "worker.ready").exists():
                    self.assertIsNone(worker.poll())
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(.02)
                self.assertEqual((root / "loads").read_text(), "x")
                image = root / "image"
                for text in ("first", "second"):
                    image.write_text(text)
                    result = subprocess.check_output(
                        [*cmd, image], timeout=5, env=dict(os.environ, BABRY_OCR_BACKGROUND="1"))
                    self.assertIn(text.encode(), result)
                self.assertEqual((root / "loads").read_text(), "x")
                with socket.socket(socket.AF_UNIX) as control:
                    control.connect(str(root / "worker.sock"))
                    control.sendall(b"stop")
                self.assertEqual(worker.wait(timeout=3), 0)
                self.assertFalse((root / "worker.ready").exists())
                result = subprocess.check_output(
                    [*cmd, image], timeout=5, env=dict(os.environ, BABRY_OCR_BACKGROUND="0"))
                self.assertIn(b"second", result)
                self.assertFalse((root / "worker.sock").exists())
            finally:
                if worker.poll() is None:
                    worker.kill()
                    worker.wait()
