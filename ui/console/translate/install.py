#!/usr/bin/env -S python3 -I
"""Installer for built-in Babry translation adapters."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


def progress(done, total, label):
    print(f"{done} {total} {label}", flush=True)


def venv_available():
    try:
        import ensurepip
        import venv  # noqa: F401
    except ImportError:
        return False
    bundled = Path(ensurepip.__file__).resolve().parent / "_bundled"
    if bundled.is_dir() and any(bundled.glob("*.whl")):
        return True
    return Path("/usr/share/python-wheels").is_dir()


def pip_matches_python(cmd):
    try:
        res = subprocess.run([*cmd, "--version"], capture_output=True, text=True, timeout=5)
    except (OSError, subprocess.SubprocessError):
        return False
    expected = f"(python {sys.version_info.major}.{sys.version_info.minor})"
    return res.returncode == 0 and expected in res.stdout.lower()


def find_local_pip():
    candidates = [("pip3", [sys.executable, "-m", "pip"])]
    if pip3 := shutil.which("pip3"):
        candidates.append(("pip3", [pip3]))
    if pip := shutil.which("pip"):
        candidates.append(("pip", [pip]))
    for label, cmd in candidates:
        if pip_matches_python(cmd):
            return (label, cmd)
    return None


def detect_installer():
    if uv := shutil.which("uv"):
        return ("uv", [uv])
    if venv_available():
        return ("venv", [sys.executable])
    if local := find_local_pip():
        return local
    raise RuntimeError("未找到可用的 uv、python3 venv 或 pip3/pip")


def build_pip_cmd(kind, tool_cmd, dest, packages, pip_mirror=None):
    dest = Path(dest)
    if kind == "uv":
        cmd = [*tool_cmd, "pip", "install", "--python", str(dest / "venv/bin/python")]
        if pip_mirror:
            cmd += ["--index-url", pip_mirror]
        return cmd + list(packages)
    if kind == "venv":
        cmd = [str(dest / "venv/bin/python"), "-m", "pip", "install", "--upgrade"]
        if pip_mirror:
            cmd += ["-i", pip_mirror]
        return cmd + list(packages)
    if kind in ("pip3", "pip"):
        target_dir = dest / "site-packages"
        cmd = [*tool_cmd, "install", "--upgrade", "--target", str(target_dir)]
        if pip_mirror:
            cmd += ["-i", pip_mirror]
        return cmd + list(packages)
    raise ValueError(f"未知安装方式: {kind}")


def prepare_runtime(kind, tool_cmd, dest):
    dest = Path(dest)
    if kind == "uv":
        subprocess.check_call([*tool_cmd, "venv", str(dest / "venv")])
        return str(dest / "venv/bin/python")
    if kind == "venv":
        subprocess.check_call([sys.executable, "-m", "venv", str(dest / "venv")])
        return str(dest / "venv/bin/python")
    if kind in ("pip3", "pip"):
        (dest / "site-packages").mkdir(parents=True, exist_ok=True)
        return sys.executable
    raise ValueError(f"未知安装方式: {kind}")


def install_nllb(dest, pip_mirror, hf_mirror):
    dest = Path(dest)
    model_dir = dest / "model"
    model_dir.mkdir(parents=True, exist_ok=True)
    kind, tool_cmd = detect_installer()
    progress(10, 100, f"准备隔离 Python 环境（{kind}）…")
    py = prepare_runtime(kind, tool_cmd, dest)
    progress(30, 100, "安装 CTranslate2 与 SentencePiece…")
    cmd = build_pip_cmd(
        kind,
        tool_cmd,
        dest,
        ["ctranslate2>=4.0", "sentencepiece", "huggingface-hub"],
        pip_mirror=pip_mirror,
    )
    subprocess.check_call(cmd)
    progress(60, 100, "下载 NLLB-200-distilled-600M (int8)…")
    env = os.environ.copy()
    if hf_mirror:
        env["HF_ENDPOINT"] = hf_mirror
    site_packages = dest / "site-packages"
    if kind in ("pip3", "pip") and site_packages.is_dir():
        existing = env.get("PYTHONPATH", "")
        env["PYTHONPATH"] = (
            f"{site_packages}{os.pathsep}{existing}" if existing else str(site_packages)
        )
    dl_script = (
        "from huggingface_hub import snapshot_download; "
        f"snapshot_download(repo_id='JustFrederik/nllb-200-distilled-600M-ct2-int8', "
        f"local_dir={str(model_dir)!r})"
    )
    subprocess.check_call([py, "-c", dl_script], env=env)
    progress(95, 100, "完成离线自检…")


def main():
    if len(sys.argv) < 3:
        raise SystemExit("用法: install.py <engine-id> <dest-dir>")
    engine_id = sys.argv[1]
    dest = Path(sys.argv[2])
    dest.mkdir(parents=True, exist_ok=True)

    pip_mirror = os.environ.get("BABRY_PIP_MIRROR") or None
    hf_mirror = os.environ.get("BABRY_HF_MIRROR") or None

    src_run = Path(__file__).resolve().parent / "run.py"
    dst_run = dest / "run.py"
    shutil.copy2(src_run, dst_run)
    os.chmod(dst_run, 0o700)
    (dest / ".babry-translate").write_text(engine_id, encoding="utf-8")

    if engine_id in ("bing", "google", "ollama"):
        if engine_id == "ollama":
            settings = dest / "settings.json"
            if not settings.exists():
                settings.write_text(
                    json.dumps(
                        {"url": "http://127.0.0.1:11434", "model": "qwen2.5:3b"},
                        indent=2,
                    ),
                    encoding="utf-8",
                )
        progress(100, 100, "安装完成")
        return

    if engine_id == "nllb-200":
        install_nllb(dest, pip_mirror, hf_mirror)
        progress(100, 100, "安装完成")
        return

    raise SystemExit(f"未知翻译引擎: {engine_id}")


if __name__ == "__main__":
    main()
