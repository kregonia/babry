import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "babry_translate_run", Path(__file__).with_name("run.py")
)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

install_spec = importlib.util.spec_from_file_location(
    "babry_translate_install", Path(__file__).with_name("install.py")
)
install_mod = importlib.util.module_from_spec(install_spec)
install_spec.loader.exec_module(install_mod)


class TranslateAdapterTest(unittest.TestCase):
    def test_google_payload_parse(self):
        payload = [[["你好", "Hello", None, None], ["世界", " world", None, None]], None, "en"]
        res = mod.parse_google_payload(payload, "zh-CN")
        self.assertEqual(res["protocol"], "babry-translate/v1")
        self.assertEqual(res["text"], "你好世界")
        self.assertEqual(res["detected_source_lang"], "en")
        self.assertEqual(res["target_lang"], "zh-CN")
        self.assertIsNone(res["error"])

    def test_bing_payload_parse(self):
        payload = [
            {
                "detectedLanguage": {"language": "en", "score": 1.0},
                "translations": [{"text": "こんにちは", "to": "ja"}],
            }
        ]
        res = mod.parse_bing_payload(payload, "ja")
        self.assertEqual(res["text"], "こんにちは")
        self.assertEqual(res["detected_source_lang"], "en")
        self.assertEqual(res["target_lang"], "ja")

        zh_payload = [
            {
                "detectedLanguage": {"language": "zh-Hans"},
                "translations": [{"text": "Hello", "to": "en"}],
            }
        ]
        zh_res = mod.parse_bing_payload(zh_payload, "en")
        self.assertEqual(zh_res["detected_source_lang"], "zh-CN")

        with self.assertRaises(RuntimeError):
            mod.parse_bing_payload({"statusCode": 401, "errorMessage": "expired"}, "zh-CN")

    def test_google_batchexecute_parse(self):
        import json

        inner = json.dumps(
            [
                [None, None, "zh-CN"],
                [
                    [
                        [
                            None,
                            None,
                            None,
                            None,
                            None,
                            [
                                ["Hello World.", None, None],
                                ["Second sentence!", None, True],
                                ["\nLast line.", None, None],
                            ],
                        ]
                    ],
                    "en",
                    1,
                    "zh-CN",
                ],
            ]
        )
        raw = ")]}'\n\n" + json.dumps([["wrb.fr", "MkEWBc", inner, None]])
        res = mod.parse_google_batchexecute(raw, "en")
        self.assertEqual(res["protocol"], "babry-translate/v1")
        self.assertEqual(res["detected_source_lang"], "zh-CN")
        self.assertEqual(res["text"], "Hello World. Second sentence!\nLast line.")
        self.assertEqual(res["target_lang"], "en")
        self.assertIsNone(res["error"])

    def test_detect_simple_source(self):
        self.assertEqual(mod.detect_simple_source("Hello world"), "en")
        self.assertEqual(mod.detect_simple_source("你好世界"), "zh-CN")
        self.assertEqual(mod.detect_simple_source("こんにちは"), "ja")
        self.assertEqual(mod.detect_simple_source("안녕하세요"), "ko")

    def test_build_pip_cmd_mirrors(self):
        mirror = "https://pypi.tuna.tsinghua.edu.cn/simple"
        pkgs = ["ctranslate2>=4.0", "sentencepiece"]
        dest = Path("/tmp/babry-test-nllb")

        uv_cmd = install_mod.build_pip_cmd("uv", ["uv"], dest, pkgs, pip_mirror=mirror)
        self.assertEqual(
            uv_cmd,
            [
                "uv",
                "pip",
                "install",
                "--python",
                str(dest / "venv/bin/python"),
                "--index-url",
                mirror,
                *pkgs,
            ],
        )

        venv_cmd = install_mod.build_pip_cmd("venv", ["python3"], dest, pkgs, pip_mirror=mirror)
        self.assertEqual(
            venv_cmd,
            [
                str(dest / "venv/bin/python"),
                "-m",
                "pip",
                "install",
                "--upgrade",
                "-i",
                mirror,
                *pkgs,
            ],
        )

        pip_cmd = install_mod.build_pip_cmd("pip3", ["pip3"], dest, pkgs, pip_mirror=mirror)
        self.assertEqual(
            pip_cmd,
            [
                "pip3",
                "install",
                "--upgrade",
                "--target",
                str(dest / "site-packages"),
                "-i",
                mirror,
                *pkgs,
            ],
        )

        no_mirror = install_mod.build_pip_cmd("pip", ["pip"], dest, pkgs, pip_mirror=None)
        self.assertNotIn("-i", no_mirror)
        self.assertNotIn("--index-url", no_mirror)


if __name__ == "__main__":
    unittest.main()
