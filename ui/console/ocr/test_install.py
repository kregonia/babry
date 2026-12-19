"""Offline unit tests for OCR installer priority, mirror URLs, and venv runner."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch

import install


class InstallerDetectionTests(unittest.TestCase):
    def test_detect_priority_uv_over_venv_over_pip(self):
        with patch("install.shutil.which", side_effect=lambda name: "/usr/bin/uv" if name == "uv" else None), \
                patch("install.venv_available", return_value=True), \
                patch("install.find_local_pip", return_value=("pip3", ["/usr/bin/pip3"])):
            self.assertEqual(install.detect_installer(), ("uv", ["/usr/bin/uv"]))

        with patch("install.shutil.which", return_value=None), \
                patch("install.venv_available", return_value=True), \
                patch("install.find_local_pip", return_value=("pip3", ["/usr/bin/pip3"])):
            self.assertEqual(install.detect_installer(), ("venv", [sys.executable]))

        with patch("install.shutil.which", return_value=None), \
                patch("install.venv_available", return_value=False), \
                patch("install.find_local_pip", return_value=("pip3", ["/usr/bin/pip3"])):
            self.assertEqual(install.detect_installer(), ("pip3", ["/usr/bin/pip3"]))

        with patch("install.shutil.which", return_value=None), \
                patch("install.venv_available", return_value=False), \
                patch("install.find_local_pip", return_value=("pip", ["/usr/bin/pip"])):
            self.assertEqual(install.detect_installer(), ("pip", ["/usr/bin/pip"]))

        with patch("install.shutil.which", return_value=None), \
                patch("install.venv_available", return_value=False), \
                patch("install.find_local_pip", return_value=None):
            self.assertEqual(install.detect_installer(), ("bundled-uv", []))

    def test_prepare_installer_env_falls_back_when_uv_and_venv_fail(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "engine"
            out_dir.mkdir()
            with patch.object(install, "OUT", out_dir), \
                    patch("install.shutil.which", side_effect=lambda name: "/usr/bin/uv" if name == "uv" else None), \
                    patch("install.venv_available", return_value=True), \
                    patch("install.find_local_pip", return_value=("pip3", ["/usr/bin/pip3"])), \
                    patch("install.subprocess.run", return_value=MagicMock(returncode=1)):
                kind, cmd, target = install.prepare_installer_env({}, allow_bundled=False)
            self.assertEqual((kind, cmd, target), ("pip3", ["/usr/bin/pip3"], out_dir / "lib"))
            self.assertFalse((out_dir / "venv").exists())
            self.assertTrue((out_dir / "lib").is_dir())


class InstallCommandAndMirrorTests(unittest.TestCase):
    def test_build_install_cmd_variants(self):
        mirrors_none = {"pip": None, "pytorch": None, "hf": None}
        mirrors_nju = {
            "pip": "https://pypi.tuna.tsinghua.edu.cn/simple",
            "pytorch": "https://mirror.nju.edu.cn/pytorch/whl",
            "hf": None,
        }
        mirrors_ali = {
            "pip": "https://mirrors.aliyun.com/pypi/simple/",
            "pytorch": "https://mirrors.aliyun.com/pytorch-wheels",
            "hf": None,
        }

        cmd_uv = install.build_install_cmd(
            "uv", ["/usr/bin/uv"], Path("/tmp/venv/bin/python3"), ["torch==2.12.0+cpu"], "CPU", mirrors_none, True
        )
        self.assertEqual(cmd_uv[:6], ["/usr/bin/uv", "pip", "install", "--python", "/tmp/venv/bin/python3", "--only-binary"])
        self.assertIn("--find-links", cmd_uv)
        self.assertIn("https://download.pytorch.org/whl/cpu/torch/", cmd_uv)

        cmd_uv_nju = install.build_install_cmd(
            "uv", ["/usr/bin/uv"], Path("/tmp/venv/bin/python3"), ["torch==2.12.0+cu130"], "CUDA", mirrors_nju, True
        )
        self.assertIn("-i", cmd_uv_nju)
        self.assertIn("https://pypi.tuna.tsinghua.edu.cn/simple", cmd_uv_nju)
        self.assertIn("--extra-index-url", cmd_uv_nju)
        self.assertIn("https://mirror.nju.edu.cn/pytorch/whl/cu130/", cmd_uv_nju)
        self.assertIn("--index-strategy", cmd_uv_nju)

        cmd_venv_ali = install.build_install_cmd(
            "venv", ["/tmp/venv/bin/python3"], Path("/tmp/venv/bin/python3"), ["torch==2.12.0+cu130"], "CUDA", mirrors_ali, True
        )
        self.assertEqual(cmd_venv_ali[:5], ["/tmp/venv/bin/python3", "-I", "-m", "pip", "install"])
        self.assertNotIn("--target", cmd_venv_ali)
        self.assertIn("--find-links", cmd_venv_ali)
        self.assertIn("https://mirrors.aliyun.com/pytorch-wheels/cu130/", cmd_venv_ali)
        self.assertNotIn("--index-strategy", cmd_venv_ali)

        cmd_pip3 = install.build_install_cmd(
            "pip3", ["/usr/bin/pip3"], Path("/tmp/lib"), ["onnxruntime==1.32.0"], "CPU", mirrors_nju, False
        )
        self.assertIn("--target", cmd_pip3)
        self.assertIn("/tmp/lib", cmd_pip3)
        self.assertIn("-i", cmd_pip3)
        self.assertNotIn("--extra-index-url", cmd_pip3)

        cmd_bundled = install.build_install_cmd(
            "bundled-uv", ["/tmp/uv"], Path("/tmp/lib"), ["torch==2.12.0+xpu"], "XPU", mirrors_none, True
        )
        self.assertIn("--no-config", cmd_bundled)
        self.assertIn("--extra-index-url", cmd_bundled)
        self.assertIn("https://download.pytorch.org/whl/xpu/", cmd_bundled)

    def test_uv_inherits_system_pip_conf_index_when_unconfigured(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pip_conf = root / "pip/pip.conf"
            pip_conf.parent.mkdir(parents=True)
            pip_conf.write_text("[global]\nindex-url = https://mirrors.nju.edu.cn/pypi/web/simple\n")

            mirrors_none = {"pip": None, "pytorch": None, "hf": None}
            env = {
                "XDG_CONFIG_HOME": str(root),
                "HOME": str(root),
                "PIP_INDEX_URL": "",
                "PIP_CONFIG_FILE": "",
                "UV_DEFAULT_INDEX": "",
                "UV_INDEX_URL": "",
                "UV_CONFIG_FILE": "",
            }
            with patch.dict(os.environ, env, clear=False), \
                    patch("install.uv_has_configured_index", return_value=False):
                cmd = install.build_install_cmd(
                    "uv", ["/usr/bin/uv"], Path("/tmp/venv/bin/python3"), ["pillow"], None, mirrors_none, False
                )
            self.assertIn("-i", cmd)
            self.assertIn("https://mirrors.nju.edu.cn/pypi/web/simple", cmd)

            with patch.dict(os.environ, env, clear=False), \
                    patch("install.uv_has_configured_index", return_value=True):
                cmd_uv_cfg = install.build_install_cmd(
                    "uv", ["/usr/bin/uv"], Path("/tmp/venv/bin/python3"), ["pillow"], None, mirrors_none, False
                )
            self.assertNotIn("-i", cmd_uv_cfg)

    def test_rewrite_hf_and_tessdata_urls(self):
        hf_url = "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/abc/inference.onnx"
        self.assertEqual(install.rewrite_hf_url(hf_url, None), [hf_url])
        self.assertEqual(
            install.rewrite_hf_url(hf_url, "https://hf-mirror.com/"),
            [
                "https://hf-mirror.com/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/abc/inference.onnx",
                hf_url,
            ],
        )

        tess_url = "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/rev1/eng.traineddata"
        self.assertEqual(
            install.tessdata_urls(tess_url, False),
            [tess_url, "https://fastly.jsdelivr.net/gh/tesseract-ocr/tessdata_fast@rev1/eng.traineddata"],
        )
        self.assertEqual(
            install.tessdata_urls(tess_url, True),
            ["https://fastly.jsdelivr.net/gh/tesseract-ocr/tessdata_fast@rev1/eng.traineddata", tess_url],
        )

    def test_parse_progress_line_for_uv_and_pip(self):
        started, finished = set(), set()
        self.assertIsNone(install.parse_progress_line("Downloading torch (750.0MiB)", started, finished))
        self.assertEqual(install.parse_progress_line("Downloaded torch (750.0MiB)", started, finished), "torch")
        self.assertEqual(started, {"torch"})
        self.assertEqual(finished, {"torch"})

        started, finished = set(), set()
        self.assertIsNone(install.parse_progress_line("Collecting numpy>=1.26", started, finished))
        self.assertEqual(
            install.parse_progress_line(
                "  Downloading https://pypi.tuna.tsinghua.edu.cn/packages/numpy-2.2.0-cp314-cp314-manylinux_2_17_x86_64.whl (16.0 MB)",
                started,
                finished,
            ),
            "numpy",
        )
        self.assertEqual(
            install.parse_progress_line("  Using cached pillow-11.1.0-cp314-cp314-manylinux_2_28_x86_64.whl (4.5 MB)", started, finished),
            "pillow",
        )
        self.assertEqual(started, {"numpy", "pillow"})
        self.assertEqual(finished, {"numpy", "pillow"})


class RunnerVenvImportTests(unittest.TestCase):
    def test_run_py_loads_from_venv_site_packages_and_lib(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            script = root / "run.py"
            shutil.copyfile(Path(__file__).with_name("run.py"), script)
            site = root / f"venv/lib/python{sys.version_info.major}.{sys.version_info.minor}/site-packages"
            site.mkdir(parents=True)
            (root / "model").mkdir()
            (root / "model/eng.traineddata").touch()
            (root / "backend").write_text("CPU")
            (site / "tesserocr.py").write_text("""
class PyTessBaseAPI:
    def __init__(self, **kwargs):
        pass
    def SetImageFile(self, path):
        pass
    def Recognize(self):
        pass
    def GetUTF8Text(self):
        return "from-venv"
    def GetTSVText(self, page):
        return ""
""")
            subprocess.check_call([sys.executable, "-I", str(script), "--check"], timeout=5)
            image = root / "img"
            image.write_text("x")
            out = subprocess.check_output(
                [sys.executable, "-I", str(script), str(image)],
                timeout=5,
                env=dict(os.environ, BABRY_OCR_BACKGROUND="0"),
                text=True,
            )
            self.assertIn("from-venv", out)
