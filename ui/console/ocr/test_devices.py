"""Offline contract tests. Run with python3 -m unittest discover -s gui/ocr."""
import socket
import unittest
from unittest.mock import patch

import devices
import run


class Devices(unittest.TestCase):
    @patch("devices.unavailable", side_effect=["missing", "", "not checked"])
    def test_auto_tries_accelerators_in_order(self, check):
        self.assertEqual(devices.choose("pp-ocrv5-mobile", "auto"), ("ROCm", ""))
        self.assertEqual([args[0][0] for args in check.call_args_list], ["CUDA", "ROCm"])

    @patch("devices.unavailable", return_value="unavailable")
    def test_explicit_device_falls_back_only_to_cpu(self, check):
        for engine in devices.ENGINES[:2]:
            for device in devices.ACCELERATORS:
                self.assertEqual(devices.choose(engine, device), ("CPU", "unavailable"))
                check.assert_called_once_with(device, engine)
                check.reset_mock()
            self.assertEqual(devices.choose(engine, "auto")[0], "CPU")
            self.assertEqual(check.call_count, 3)
            check.reset_mock()

    @patch("devices.unavailable")
    def test_cpu_and_tesseract_do_not_load_gpu_drivers(self, check):
        for device in ("auto", "CPU", *devices.ACCELERATORS):
            self.assertEqual(devices.choose("tesseract", device)[0], "CPU")
        for engine in devices.ENGINES:
            self.assertEqual(devices.choose(engine, "CPU"), ("CPU", ""))
        check.assert_not_called()

    def test_invalid_keys_are_rejected(self):
        with self.assertRaises(ValueError):
            devices.choose("paddle-ocr-1.8", "../other")
        with self.assertRaises(ValueError):
            devices.choose("external", "auto")

    @patch("run.actual")
    @patch("run.load_backend")
    def test_driver_loss_retries_the_same_image_once(self, load, actual):
        def broken(data, peer):
            raise RuntimeError("device lost")

        def cpu(data, peer):
            return {"text": data.decode()}

        load.return_value = cpu
        a, b = socket.socketpair()
        with a, b:
            backend, recognize, result = run.infer("XPU", broken, b"test", a)
            self.assertEqual((backend, recognize, result), ("CPU", cpu, {"text": "test"}))
            with self.assertRaises(RuntimeError):
                run.infer("CPU", broken, b"test", a)
        load.assert_called_once_with("CPU")
        actual.assert_called_once_with("CPU")
