"""Build into a private temporary directory. Only the GUI publishes the result."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time
from urllib.parse import unquote
from urllib.request import urlopen
import zipfile

WORK = Path(__file__).resolve().parent
OUT = WORK / "engine"
ASSETS = json.loads((WORK / "assets.json").read_text())
sys.path.insert(0, str(WORK))
import devices

ABI = f"cp{sys.version_info.major}{sys.version_info.minor}"


def report(done, total, message):
    print(done, total, message, flush=True)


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


def paddle_libs(wheel, engine, backend):
    uv = WORK / "uv"
    with zipfile.ZipFile(wheel) as archive, uv.open("wb") as binary:
        name = next(n for n in archive.namelist() if n.endswith("/scripts/uv"))
        with archive.open(name) as src:
            shutil.copyfileobj(src, binary)
    uv.chmod(0o700)
    os.environ.update(UV_SYSTEM_CERTS="1", UV_HTTP_RETRIES="4", UV_HTTP_TIMEOUT="100")
    report(0, 0, f"正在解析 {backend} 运行库")
    args = [
        uv, "pip", "install", "--no-config", "--no-cache", "--only-binary", ":all:",
        "--target", OUT / "lib", "--python", sys.executable,
    ]
    mobile = engine == "pp-ocrv5-mobile"
    if mobile:
        args += ["opencv-python-headless==5.1.0.95", "numpy"]
    if mobile and backend == "CPU":
        args.append("onnxruntime==1.32.0")
    else:
        flavor = {"CUDA": "cu130", "ROCm": "rocm7.2", "XPU": "xpu", "CPU": "cpu"}[backend]
        index = f"https://download.pytorch.org/whl/{flavor}/"
        if backend in ("XPU", "ROCm"):
            args += ["--index", index]
        else:
            args += ["--find-links", index + "torch/", "--find-links", index + "torchvision/"]
        torch = f"torch==2.12.0+{flavor}"
        if backend == "ROCm":
            # This >6 GB wheel lacks separate index metadata. Fetch it once,
            # with byte progress, before uv resolves its remaining dependencies.
            url, sha, size = ASSETS["rocm"][ABI]
            torch = WORK / unquote(url.rsplit("/", 1)[-1])
            report(0, size, "正在下载 ROCm 运行库")
            try:
                download(torch, url, sha, size, 0, size)
            except (OSError, ValueError) as exc:
                torch.unlink(missing_ok=True)
                raise RuntimeError("ROCm 运行库下载失败") from exc
        args += [torch, f"torchvision==0.27.0+{flavor}",
                 "transformers==5.25.0", "pillow", "jinja2", "sentencepiece"]
    # uv emits one start/finish pair for each large wheel. Do not count extracted
    # bytes as network traffic, or include these wheels in the model byte total.
    with subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True) as process:
        started, finished = set(), set()
        for line in process.stdout:
            print(line, file=sys.stderr, end="")
            fields = line.split()
            if len(fields) < 2:
                continue
            if fields[0] == "Downloading":
                started.add(fields[1])
            elif fields[0] == "Downloaded":
                finished.add(fields[1])
                report(len(finished), len(started), f"下载 {backend} 运行库 · {fields[1]}")
        if process.wait():
            raise RuntimeError(f"{backend} 运行库安装失败，请检查网络和磁盘空间")


def model_files(engine, backend):
    if engine == "pp-ocrv5-mobile":
        kind = "onnx" if backend == "CPU" else "safetensors"
        return ASSETS["mobile"][kind]
    if engine == "tesseract":
        files = ASSETS["tessdata"]
        base = "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/" + ASSETS["tess_rev"]
    else:
        files = ASSETS["model"]
        base = "https://huggingface.co/PaddlePaddle/PaddleOCR-VL-1.8/resolve/" + ASSETS["model_rev"]
    return {name: [f"{base}/{name}", *spec] for name, spec in files.items()}


def valid(path, digest, size):
    if not path.is_file() or path.is_symlink() or path.stat().st_size != size:
        return False
    sha = hashlib.sha256()
    with path.open("rb") as file:
        while data := file.read(1024 * 1024):
            sha.update(data)
    return sha.hexdigest() == digest


def prepare(engine, backend, wheel):
    model = OUT / "model"
    model.mkdir(parents=True, exist_ok=True)
    if engine == "tesseract":
        with zipfile.ZipFile(wheel) as archive:
            archive.extractall(OUT / "lib")
    else:
        paddle_libs(wheel, engine, backend)
    files = model_files(engine, backend)
    total = sum(spec[2] for spec in files.values())
    done = 0
    report(0, total, "正在准备模型")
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
            download(dest, url, digest, size, done, total)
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
    os.environ.update(TMPDIR=str(WORK), XDG_CACHE_HOME=str(WORK / "cache"))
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
            and (old / "lib").is_dir() and (old / "model").is_dir()):
        (WORK / "requested").write_text(requested)
        (WORK / "reason").write_text(reason)
        return
    if engine == "tesseract":
        if ABI not in ASSETS["tesserocr"]:
            sys.exit("Tesseract 需要 Python 3.10–3.15")
        wheel, package = WORK / "tesserocr.whl", ASSETS["tesserocr"][ABI]
    else:
        if not (11 <= sys.version_info.minor <= 14):
            sys.exit("Paddle 需要 Python 3.11–3.14")
        wheel, package = WORK / "uv.whl", ASSETS["uv"]
    report(0, package[2], f"{reason or '检测完成'} · {backend}")
    download(wheel, *package, 0, package[2])
    try:
        prepare(engine, backend, wheel)
    except (RuntimeError, subprocess.SubprocessError) as exc:
        if backend == "CPU":
            raise
        print(exc, file=sys.stderr)
        reason = f"{backend} 安装或验证失败"
        report(0, 0, reason + "，回退 CPU")
        if engine == "paddle-ocr-1.8":
            (OUT / "model").rename(WORK / "verified-model")
        shutil.rmtree(OUT)
        if engine == "paddle-ocr-1.8":
            OUT.mkdir()
            (WORK / "verified-model").rename(OUT / "model")
        prepare(engine, "CPU", wheel)
    (OUT / "abi").write_text(ABI)
    (OUT / "requested").write_text(requested)
    (OUT / "reason").write_text(reason)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as exc:
        sys.exit(f"安装步骤失败 ({exc.returncode})")
    except Exception as exc:
        sys.exit(str(exc))
