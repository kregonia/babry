"""Build into a private temporary directory. Only the GUI publishes the result."""
import configparser
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import time
try:
    import tomllib
except ModuleNotFoundError:
    tomllib = None
from urllib.parse import unquote, urljoin
from urllib.request import urlopen
import zipfile

WORK = Path(__file__).resolve().parent if "__file__" in globals() else Path.cwd()
OUT = WORK / "engine"
ABI = f"cp{sys.version_info.major}{sys.version_info.minor}"
DEFAULT_PYTORCH_BASE = "https://download.pytorch.org/whl"
DEFAULT_HF_BASE = "https://huggingface.co"
_ASSETS = None


def load_assets():
    global _ASSETS
    if _ASSETS is None:
        _ASSETS = json.loads((WORK / "assets.json").read_text())
    return _ASSETS


def report(done, total, message):
    print(done, total, message, flush=True)


def mirror_env(name):
    val = os.environ.get(name, "").strip()
    if val.startswith("https://") and len(val) > len("https://"):
        return val
    return None


def get_mirrors():
    return {
        "pip": mirror_env("BABRY_PIP_MIRROR"),
        "pytorch": mirror_env("BABRY_PYTORCH_MIRROR"),
        "hf": mirror_env("BABRY_HF_MIRROR") or mirror_env("HF_ENDPOINT"),
    }


def _config_home():
    xdg = os.environ.get("XDG_CONFIG_HOME", "").strip()
    if xdg and Path(xdg).is_absolute():
        return Path(xdg)
    return Path.home() / ".config"


def uv_has_configured_index():
    for var in ("UV_DEFAULT_INDEX", "UV_INDEX_URL"):
        if os.environ.get(var, "").strip():
            return True
    if tomllib is None:
        return False
    paths = []
    if explicit := os.environ.get("UV_CONFIG_FILE", "").strip():
        paths.append(Path(explicit))
    paths += [_config_home() / "uv/uv.toml", Path("/etc/uv/uv.toml")]
    for path in paths:
        if not path.is_file():
            continue
        try:
            data = tomllib.loads(path.read_text(encoding="utf-8"))
        except (OSError, tomllib.TOMLDecodeError):
            continue
        sections = [data]
        if isinstance(data.get("pip"), dict):
            sections.append(data["pip"])
        for section in sections:
            for key in ("index-url", "default-index", "index"):
                if section.get(key):
                    return True
    return False


def read_pip_conf_index(path):
    if not path.is_file():
        return None
    parser = configparser.ConfigParser()
    try:
        parser.read(path, encoding="utf-8")
    except (OSError, configparser.Error):
        return None
    for section in ("global", "install"):
        if parser.has_option(section, "index-url"):
            val = parser.get(section, "index-url").strip()
            if val.startswith("https://") and len(val) > len("https://"):
                return val
    return None


def system_pip_index_url():
    if env_url := mirror_env("PIP_INDEX_URL"):
        return env_url
    paths = []
    if explicit := os.environ.get("PIP_CONFIG_FILE", "").strip():
        paths.append(Path(explicit))
    paths += [
        _config_home() / "pip/pip.conf",
        Path.home() / ".pip/pip.conf",
        Path("/etc/pip.conf"),
    ]
    for path in paths:
        if found := read_pip_conf_index(path):
            return found
    return None


def rewrite_hf_url(url, hf_mirror):
    prefix = DEFAULT_HF_BASE + "/"
    if hf_mirror and url.startswith(prefix):
        return [f"{hf_mirror.rstrip('/')}/{url[len(prefix):]}", url]
    return [url]


def tessdata_urls(url, use_mirror):
    prefix = "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/"
    if url.startswith(prefix):
        rest = url[len(prefix):]
        if "/" in rest:
            rev, name = rest.split("/", 1)
            cdn = f"https://fastly.jsdelivr.net/gh/tesseract-ocr/tessdata_fast@{rev}/{name}"
            return [cdn, url] if use_mirror else [url, cdn]
    return [url]


def mirror_wheel_urls(pip_mirror, pkg_name, official_url):
    urls = []
    if pip_mirror:
        filename = unquote(official_url.rsplit("/", 1)[-1])
        index_url = f"{pip_mirror.rstrip('/')}/{pkg_name}/"
        try:
            with urlopen(index_url, timeout=15) as resp:
                if resp.url.startswith("https://"):
                    html = resp.read(2 * 1024 * 1024).decode("utf-8", "ignore")
                    match = re.search(
                        r'href=["\']([^"\']*/' + re.escape(filename) + r'(?:#[^"\']*)?)["\']',
                        html,
                    )
                    if match:
                        candidate = urljoin(resp.url, match.group(1)).split("#", 1)[0]
                        if candidate.startswith("https://"):
                            urls.append(candidate)
        except (OSError, ValueError):
            pass
    urls.append(official_url)
    return urls


def download(path, url, digest, size, done, total):
    for attempt in range(3):
        try:
            hashed = hashlib.sha256()
            last = 0
            with urlopen(url, timeout=60) as src, path.open("wb") as file:
                if not src.url.startswith("https://"):
                    raise ValueError("非 HTTPS 下载")
                while data := src.read(256 * 1024):
                    file.write(data)
                    hashed.update(data)
                    if file.tell() > size:
                        raise ValueError("文件大小异常")
                    now = time.monotonic()
                    if now - last > 0.12:
                        report(done + file.tell(), total, path.name)
                        last = now
            if path.stat().st_size != size or hashed.hexdigest() != digest:
                raise ValueError(f"{path.name} 校验失败")
            report(done + size, total, path.name)
            return
        except OSError as error:
            if attempt == 2:
                raise
            report(done, total, f"重试 {path.name} · {error}")
            time.sleep(2 ** attempt)


def download_candidates(path, urls, digest, size, done, total):
    last_exc = None
    for index, url in enumerate(urls):
        try:
            download(path, url, digest, size, done, total)
            return
        except (OSError, ValueError) as exc:
            last_exc = exc
            path.unlink(missing_ok=True)
            if index + 1 < len(urls):
                report(done, total, f"镜像不可用，切换备用源 · {path.name}")
    raise last_exc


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
    return ("bundled-uv", [])


def installer_label(kind=None):
    if kind is None:
        kind, _ = detect_installer()
    return {
        "uv": "uv（独立虚拟环境）",
        "venv": "python3 -m venv（独立虚拟环境）",
        "pip3": "pip3（安装到独立目录）",
        "pip": "pip（安装到独立目录）",
        "bundled-uv": "未检测到 uv、venv 或 pip",
    }[kind]


def venv_python_path(venv_dir):
    py = venv_dir / "bin" / "python3"
    if py.exists():
        return py
    return venv_dir / "bin" / "python"


def prepare_bundled_uv(mirrors):
    assets = load_assets()
    url, sha, size = assets["uv"]
    wheel = WORK / "uv.whl"
    report(0, size, "正在下载内置 uv")
    urls = mirror_wheel_urls(mirrors.get("pip"), "uv", url)
    download_candidates(wheel, urls, sha, size, 0, size)
    uv = WORK / "uv"
    with zipfile.ZipFile(wheel) as archive, uv.open("wb") as binary:
        name = next(n for n in archive.namelist() if n.endswith("/scripts/uv"))
        with archive.open(name) as src:
            shutil.copyfileobj(src, binary)
    uv.chmod(0o700)
    (OUT / "lib").mkdir(parents=True, exist_ok=True)
    return ("bundled-uv", [str(uv)], OUT / "lib")


def prepare_installer_env(mirrors, allow_bundled=True):
    venv_dir = OUT / "venv"
    if uv := shutil.which("uv"):
        shutil.rmtree(venv_dir, ignore_errors=True)
        try:
            res = subprocess.run(
                [uv, "venv", str(venv_dir), "--python", sys.executable],
                capture_output=True, text=True, timeout=60,
            )
            venv_py = venv_python_path(venv_dir)
            if res.returncode == 0 and venv_py.exists():
                return ("uv", [uv], venv_py)
        except (OSError, subprocess.SubprocessError):
            pass
        shutil.rmtree(venv_dir, ignore_errors=True)

    if venv_available():
        shutil.rmtree(venv_dir, ignore_errors=True)
        try:
            res = subprocess.run(
                [sys.executable, "-I", "-m", "venv", str(venv_dir)],
                capture_output=True, text=True, timeout=120,
            )
            venv_py = venv_python_path(venv_dir)
            if res.returncode == 0 and venv_py.exists():
                check = subprocess.run(
                    [str(venv_py), "-I", "-m", "pip", "--version"],
                    capture_output=True, text=True, timeout=15,
                )
                if check.returncode == 0:
                    return ("venv", [str(venv_py)], venv_py)
        except (OSError, subprocess.SubprocessError):
            pass
        shutil.rmtree(venv_dir, ignore_errors=True)

    if local := find_local_pip():
        label, cmd = local
        (OUT / "lib").mkdir(parents=True, exist_ok=True)
        return (label, cmd, OUT / "lib")

    if not allow_bundled:
        return None
    return prepare_bundled_uv(mirrors)


def pytorch_index_args(tool_kind, backend, pytorch_mirror):
    flavor = {"CUDA": "cu130", "ROCm": "rocm7.2", "XPU": "xpu", "CPU": "cpu"}[backend]
    base = (pytorch_mirror or DEFAULT_PYTORCH_BASE).rstrip("/")
    index = f"{base}/{flavor}/"
    if "mirrors.aliyun.com/pytorch-wheels" in index:
        return ["--find-links", index]
    if pytorch_mirror is None and backend not in ("XPU", "ROCm"):
        return ["--find-links", index + "torch/", "--find-links", index + "torchvision/"]
    if tool_kind in ("uv", "bundled-uv"):
        return ["--extra-index-url", index, "--index-strategy", "unsafe-best-match"]
    return ["--extra-index-url", index]


def build_install_cmd(tool_kind, tool_cmd, target, packages, backend, mirrors, need_torch):
    if tool_kind == "uv":
        cmd = [*tool_cmd, "pip", "install", "--python", str(target), "--only-binary", ":all:"]
    elif tool_kind == "bundled-uv":
        cmd = [
            *tool_cmd, "pip", "install", "--no-config", "--no-cache",
            "--only-binary", ":all:", "--target", str(target), "--python", sys.executable,
        ]
    elif tool_kind == "venv":
        cmd = [
            str(target), "-I", "-m", "pip", "install", "--only-binary", ":all:",
            "--no-input", "--disable-pip-version-check", "--progress-bar", "off",
        ]
    else:
        cmd = [
            *tool_cmd, "install", "--only-binary", ":all:", "--no-input",
            "--disable-pip-version-check", "--progress-bar", "off", "--target", str(target),
        ]
    pip_index = mirrors.get("pip")
    if not pip_index and tool_kind in ("uv", "bundled-uv") and not uv_has_configured_index():
        pip_index = system_pip_index_url()
    if pip_index:
        cmd += ["-i", pip_index]
    if need_torch and backend is not None:
        cmd += pytorch_index_args(tool_kind, backend, mirrors.get("pytorch"))
    cmd += packages
    return cmd


def parse_progress_line(line, started, finished):
    fields = line.strip().split()
    if len(fields) < 2:
        return None
    head, target = fields[0], fields[1]
    if head == "Downloading":
        if "/" in target or target.endswith(".whl"):
            name = unquote(target.rsplit("/", 1)[-1]).split("-", 1)[0]
            started.add(name)
            finished.add(name)
            return name
        started.add(target)
        return None
    if head == "Downloaded":
        finished.add(target)
        return target
    if head == "Collecting":
        pkg = re.split(r"[=<>!~\[;]", target, maxsplit=1)[0]
        if pkg:
            started.add(pkg)
        return None
    if head == "Using" and target == "cached" and len(fields) >= 3:
        name = unquote(fields[2].rsplit("/", 1)[-1]).split("-", 1)[0]
        started.add(name)
        finished.add(name)
        return name
    return None


def run_pip_install(cmd, label, heading):
    report(0, 0, heading)
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as process:
        started, finished = set(), set()
        for line in process.stdout:
            print(line, file=sys.stderr, end="")
            if pkg := parse_progress_line(line, started, finished):
                report(len(finished), len(started), f"{label} · {pkg}")
        if process.wait():
            raise RuntimeError(f"运行库安装失败（{label}），请检查网络、镜像或磁盘空间")


def paddle_libs(engine, backend, mirrors):
    tool_kind, tool_cmd, target = prepare_installer_env(mirrors, allow_bundled=True)
    mobile = engine == "pp-ocrv5-mobile"
    packages = []
    if mobile:
        packages += ["opencv-python-headless==5.1.0.95", "numpy"]
    need_torch = not (mobile and backend == "CPU")
    if not need_torch:
        packages.append("onnxruntime==1.32.0")
    else:
        flavor = {"CUDA": "cu130", "ROCm": "rocm7.2", "XPU": "xpu", "CPU": "cpu"}[backend]
        torch_pkg = f"torch==2.12.0+{flavor}"
        if backend == "ROCm":
            # This >6 GB wheel lacks separate index metadata. Fetch it once,
            # with byte progress, before resolving its remaining dependencies.
            url, sha, size = load_assets()["rocm"][ABI]
            filename = unquote(url.rsplit("/", 1)[-1])
            torch_path = WORK / filename
            urls = (
                [f"{mirrors['pytorch'].rstrip('/')}/rocm7.2/{filename}", url]
                if mirrors.get("pytorch")
                else [url]
            )
            report(0, size, "正在下载 ROCm 运行库")
            try:
                download_candidates(torch_path, urls, sha, size, 0, size)
            except (OSError, ValueError) as exc:
                torch_path.unlink(missing_ok=True)
                raise RuntimeError("ROCm 运行库下载失败") from exc
            torch_pkg = str(torch_path)
        packages += [
            torch_pkg, f"torchvision==0.27.0+{flavor}",
            "transformers==5.25.0", "pillow", "jinja2", "sentencepiece",
        ]

    cmd = build_install_cmd(tool_kind, tool_cmd, target, packages, backend, mirrors, need_torch)
    run_pip_install(
        cmd,
        f"下载 {backend} 运行库 · {tool_kind}",
        f"正在使用 {tool_kind} 解析 {backend} 运行库",
    )


def model_files(engine, backend):
    assets = load_assets()
    if engine == "pp-ocrv5-mobile":
        kind = "onnx" if backend == "CPU" else "safetensors"
        return assets["mobile"][kind]
    if engine == "tesseract":
        files = assets["tessdata"]
        base = "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/" + assets["tess_rev"]
    else:
        files = assets["model"]
        base = "https://huggingface.co/PaddlePaddle/PaddleOCR-VL-1.8/resolve/" + assets["model_rev"]
    return {name: [f"{base}/{name}", *spec] for name, spec in files.items()}


def valid(path, digest, size):
    if not path.is_file() or path.is_symlink() or path.stat().st_size != size:
        return False
    sha = hashlib.sha256()
    with path.open("rb") as file:
        while data := file.read(1024 * 1024):
            sha.update(data)
    return sha.hexdigest() == digest


def install_tesseract(mirrors):
    installed = False
    if mirrors.get("pip"):
        if env := prepare_installer_env(mirrors, allow_bundled=False):
            tool_kind, tool_cmd, target = env
            cmd = build_install_cmd(
                tool_kind, tool_cmd, target, ["--no-deps", "tesserocr==2.13.0"], None, mirrors, False
            )
            try:
                run_pip_install(cmd, f"安装 tesserocr · {tool_kind}", f"正在使用 {tool_kind} 安装 tesserocr")
                installed = True
            except RuntimeError:
                shutil.rmtree(OUT / "venv", ignore_errors=True)
    if not installed:
        url, sha, size = load_assets()["tesserocr"][ABI]
        wheel = WORK / "tesserocr.whl"
        report(0, size, "正在下载 tesserocr")
        download_candidates(
            wheel, mirror_wheel_urls(mirrors.get("pip"), "tesserocr", url), sha, size, 0, size
        )
        with zipfile.ZipFile(wheel) as archive:
            archive.extractall(OUT / "lib")


def prepare(engine, backend, mirrors):
    model = OUT / "model"
    model.mkdir(parents=True, exist_ok=True)
    if engine == "tesseract":
        install_tesseract(mirrors)
    else:
        paddle_libs(engine, backend, mirrors)
    files = model_files(engine, backend)
    total = sum(spec[2] for spec in files.values())
    done = 0
    report(0, total, "正在准备模型")
    use_mirror = any(mirrors.values())
    for name, (url, digest, size) in files.items():
        dest = model / name
        dest.parent.mkdir(exist_ok=True)
        old = WORK.parent / engine / "model" / name
        if valid(dest, digest, size):
            report(done + size, total, "复用已校验的模型")
        elif valid(old, digest, size):
            shutil.copyfile(old, dest)
            report(done + size, total, "复用已校验的模型")
        else:
            urls = (
                tessdata_urls(url, use_mirror)
                if engine == "tesseract"
                else rewrite_hf_url(url, mirrors.get("hf"))
            )
            download_candidates(dest, urls, digest, size, done, total)
        done += size

    label = "首次编译 Intel XPU 算子，可能需要数分钟" if backend == "XPU" else f"正在验证 {backend} 识别引擎"
    report(total, total, label)
    script = OUT / "run.py"
    shutil.copyfile(WORK / "run.py", script)
    script.chmod(0o700)
    if engine == "pp-ocrv5-mobile":
        shutil.copyfile(WORK / "mobile.py", OUT / "mobile.py")
    (OUT / "backend").write_text(backend)
    subprocess.run([sys.executable, "-I", script, "--check"], check=True,
                   timeout=600 if backend == "XPU" else 180)


def main():
    os.umask(0o077)
    if platform.machine() != "x86_64" or sys.platform != "linux":
        sys.exit("内置安装仅支持 Linux x86_64")
    os.environ.update(
        TMPDIR=str(WORK),
        XDG_CACHE_HOME=str(WORK / "cache"),
        UV_SYSTEM_CERTS="1",
        UV_HTTP_RETRIES="4",
        UV_HTTP_TIMEOUT="100",
        UV_CACHE_DIR=str(WORK / "cache/uv"),
        PIP_CACHE_DIR=str(WORK / "cache/pip"),
    )
    sys.path.insert(0, str(WORK))
    import devices

    assets = load_assets()
    mirrors = get_mirrors()
    engine, requested = sys.argv[1:3]
    backend, reason = devices.choose(engine, requested)
    old = WORK.parent / engine
    # Switching e.g. auto → CUDA on the same working runtime is a preference
    # change. Do not download several GB or replace a warm worker.
    if (old.is_dir() and not old.is_symlink()
            and (old / ".babry-ocr").is_file() and (old / ".babry-ocr").read_text() == engine
            and (old / "abi").is_file() and (old / "abi").read_text() == ABI
            and (old / "backend").read_text() == backend == (old / "runtime").read_text()
            and (old / "run.py").read_bytes() == (WORK / "run.py").read_bytes()
            and (engine != "pp-ocrv5-mobile" or
                 (old / "mobile.py").read_bytes() == (WORK / "mobile.py").read_bytes())
            and ((old / "venv").is_dir() or (old / "lib").is_dir())
            and (old / "model").is_dir()):
        (WORK / "requested").write_text(requested)
        (WORK / "reason").write_text(reason)
        return
    if engine == "tesseract":
        if ABI not in assets["tesserocr"]:
            sys.exit("Tesseract 需要 Python 3.10–3.15")
    else:
        if not (11 <= sys.version_info.minor <= 14):
            sys.exit("Paddle 需要 Python 3.11–3.14")
    report(0, 0, f"{reason or '检测完成'} · {backend} · {installer_label()}")
    try:
        prepare(engine, backend, mirrors)
    except (RuntimeError, subprocess.SubprocessError) as exc:
        if backend == "CPU":
            raise
        print(exc, file=sys.stderr)
        reason = f"{backend} 安装或验证失败"
        report(0, 0, reason + "，改用 CPU")
        if engine == "paddle-ocr-1.8":
            (OUT / "model").rename(WORK / "verified-model")
        shutil.rmtree(OUT)
        if engine == "paddle-ocr-1.8":
            OUT.mkdir()
            (WORK / "verified-model").rename(OUT / "model")
        prepare(engine, "CPU", mirrors)
    (OUT / "abi").write_text(ABI)
    (OUT / "requested").write_text(requested)
    (OUT / "reason").write_text(reason)


if __name__ == "__main__":
    if "--probe-installer" in sys.argv[1:]:
        print(installer_label())
        sys.exit(0)
    try:
        main()
    except subprocess.CalledProcessError as exc:
        sys.exit(f"安装步骤失败（退出码 {exc.returncode}）")
    except Exception as exc:
        sys.exit(str(exc))
