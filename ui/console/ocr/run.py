#!/usr/bin/env -S python3 -I
"""Private, local-only Babry OCR v1 adapter. No image data is persisted."""
import fcntl
import io
import json
import os
from pathlib import Path
import sys
import select
import socket
import subprocess
import time

BASE = Path(__file__).resolve().parent


def load_tesseract():
    import tesserocr as tess

    api = tess.PyTessBaseAPI(path=str(BASE / "model"), lang="chi_sim+eng", psm=6)

    def recognize(data, peer):
        if not data:
            return {}
        # Pass encoded PNG bytes to Leptonica without a persistent image file.
        with os.fdopen(os.memfd_create("babry-ocr"), "wb") as image:
            image.write(data)
            image.flush()
            api.SetImageFile(f"/proc/self/fd/{image.fileno()}")
        api.Recognize()
        blocks = []
        for line in api.GetTSVText(0).splitlines():
            fields = line.split("\t", 11)
            if len(fields) == 12 and fields[0] == "5" and fields[11].strip():
                blocks.append(dict(text=fields[11], box=list(map(int, fields[6:10])),
                                   confidence=float(fields[10]) / 100))
        return dict(version=1, text=api.GetUTF8Text().strip(), blocks=blocks)

    return recognize


def load_model(device):
    import torch
    from PIL import Image
    from transformers import AutoProcessor, AutoModelForImageTextToText, StoppingCriteria

    class Cancelled(StoppingCriteria):
        def __init__(self, peer):
            self.peer = peer

        def __call__(self, *args, **kwargs):
            return bool(select.select([self.peer], [], [], 0)[0])

    dtype = torch.float32
    if device != "cpu":
        dtype = torch.bfloat16 if getattr(torch, device).is_bf16_supported() else torch.float16
    model_dir = str(BASE / "model")
    opts = dict(local_files_only=True, trust_remote_code=False)
    processor = AutoProcessor.from_pretrained(model_dir, **opts)
    model = AutoModelForImageTextToText.from_pretrained(
        model_dir, dtype=dtype, **opts
    ).to(device).eval()

    @torch.inference_mode()
    def recognize(data, peer):
        if data:
            with Image.open(io.BytesIO(data)) as im:
                image = im.convert("RGB")
        else:
            image = Image.new("RGB", (280, 112), "white")
        chat = [{"role": "user", "content": [
            {"type": "image", "image": image}, {"type": "text", "text": "OCR:"}
        ]}]
        batch = processor.apply_chat_template(
            chat, add_generation_prompt=True, tokenize=True,
            return_tensors="pt", return_dict=True,
        )
        batch = batch.to(device, dtype)
        # The published generation_config disables KV reuse.
        ids = model.generate(**batch, use_cache=True, max_new_tokens=512 if data else 2,
                             do_sample=False, stopping_criteria=[Cancelled(peer)])
        text = processor.decode(ids[0, batch["input_ids"].shape[-1]:], skip_special_tokens=True)
        return {"version": 1, "text": text.strip(), "blocks": []}

    return recognize


def load_backend(backend):
    if (BASE / "model/eng.traineddata").is_file():
        return load_tesseract()
    if (BASE / "model/det/inference.onnx").exists():
        import mobile
        return mobile.load("cpu")
    import torch
    torch.set_num_threads(min(6, os.cpu_count() or 1))
    device = "cpu"
    if backend in ("CUDA", "ROCm"):
        if not torch.cuda.is_available() or bool(torch.version.hip) != (backend == "ROCm"):
            raise RuntimeError(f"{backend} 不可用")
        # PyTorch ROCm builds intentionally reuse the cuda API.
        device = "cuda"
    elif backend == "XPU":
        import warnings
        with warnings.catch_warnings(record=True) as notices:
            if not torch.xpu.is_available():
                raise RuntimeError("XPU 不可用")
        if any("not officially supported" in str(w.message) for w in notices):
            (BASE / "warning").write_text("此核显未获 PyTorch 官方支持，建议先测试识别效果")
        device = "xpu"
    if (BASE / "mobile.py").exists():
        import mobile
        return mobile.load(device)
    return load_model(device)


def actual(backend):
    dest = BASE / "runtime"
    if not dest.exists() or dest.read_text() != backend:
        tmp = dest.with_suffix(f".{os.getpid()}")
        tmp.write_text(backend)
        tmp.replace(dest)


def infer(backend, recognize, data, peer):
    try:
        if recognize is None:
            recognize = load_backend(backend)
        result = recognize(data, peer)
    except Exception:
        if backend == "CPU":
            raise
        # Retry the same image locally if a driver disappears or runs out of memory.
        recognize = None
    else:
        actual(backend)
        return backend, recognize, result
    actual("CPU")
    recognize = load_backend("CPU")
    return "CPU", recognize, recognize(data, peer)


# One local worker per installation. The lock handles simultaneous first requests;
# the private socket carries image bytes, never filenames or shell commands.
SOCKET = Path("worker.sock")


def serve():
    import queue
    import threading

    # Hold the directory lock (main) and the singleton lock until process exit.
    lock = open("worker.lock", "a")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        return
    ready = BASE / "worker.ready"
    error = BASE / "worker.error"
    for marker in (SOCKET, ready, error):
        marker.unlink(missing_ok=True)
    pending = queue.Queue(maxsize=4)
    server = socket.socket(socket.AF_UNIX)
    server.bind(str(SOCKET))
    server.listen(4)

    def cleanup():
        ready.unlink(missing_ok=True)
        SOCKET.unlink(missing_ok=True)

    def accept():
        # Keep the stop command responsive even during slow GPU initialization.
        while True:
            conn, _ = server.accept()
            try:
                conn.settimeout(5)
                header = conn.recv(4, socket.MSG_WAITALL)
                while header and len(header) < 4:
                    extra = conn.recv(4 - len(header))
                    if not extra:
                        break
                    header += extra
                if header == b"stop":
                    cleanup()
                    os._exit(0)
                size = int.from_bytes(header, "big")
                if len(header) == 4 and size <= 256 * 1024 * 1024:
                    pending.put_nowait((conn, size))
                    continue
            except (OSError, queue.Full):
                pass
            conn.close()

    threading.Thread(target=accept, daemon=True).start()
    try:
        backend = (BASE / "backend").read_text()
        peer, client = socket.socketpair()
        with peer, client:
            backend, recognize, _ = infer(backend, None, b"", peer)
        ready.touch()
        while True:
            conn, size = pending.get()
            with conn:
                try:
                    with conn.makefile("rb") as reader:
                        data = reader.read(size)
                    if len(data) != size or select.select([conn], [], [], 0)[0]:
                        continue
                    backend, recognize, reply = infer(backend, recognize, data, conn)
                except Exception as exc:
                    reply = dict(version=1, error=str(exc))
                finally:
                    data = None
                try:
                    conn.sendall(json.dumps(reply).encode())
                except OSError:
                    pass
                del reply
    except Exception as exc:
        error.write_text(str(exc)[:300])
        raise
    finally:
        cleanup()


def launch():
    command = [sys.executable, "-I", str(BASE / "run.py"), "--serve"]
    if os.environ.get("BABRY_MEMORY_LIMITS") == "1":
        command = ["systemd-run", "--user", "--quiet", "--scope", "--collect", *command]
    subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=True)


def request(path):
    data = Path(path).read_bytes() if path else b""
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(600 if path is None else 180)
        for attempt in range(100):
            try:
                client.connect(str(SOCKET))
                break
            except (ConnectionRefusedError, FileNotFoundError):
                if attempt == 0:
                    launch()
                time.sleep(0.05)
        else:
            raise RuntimeError("无法启动 OCR 后台进程")
        client.sendall(len(data).to_bytes(4, "big"))
        client.sendall(data)
        with client.makefile("rb") as reader:
            return json.load(reader)


def main():
    os.umask(0o077)
    # Intel's wheels place SYCL and oneMKL in <target>/lib. The ELF loader
    # reads LD_LIBRARY_PATH at exec time. Limit it to the private worker/check.
    if (sys.argv[1] in ("--serve", "--check") or os.getenv("BABRY_OCR_BACKGROUND") == "0") and (BASE / "backend").read_text() == "XPU":
        extra_libs = [str(p) for p in (BASE / "venv/lib", BASE / "lib/lib") if p.is_dir()]
        current = os.environ.get("LD_LIBRARY_PATH", "")
        parts = [p for p in current.split(os.pathsep) if p]
        missing = [p for p in extra_libs if p not in parts]
        if missing:
            os.environ["LD_LIBRARY_PATH"] = os.pathsep.join([*missing, *parts])
            os.execv(sys.executable, [sys.executable, "-I", str(BASE / "run.py"), sys.argv[1]])
    lock = os.open(BASE, os.O_RDONLY | os.O_DIRECTORY)
    fcntl.flock(lock, fcntl.LOCK_SH)
    arg = sys.argv[1]
    path = None if arg.startswith("--") else str(Path(arg).absolute())
    os.chdir(BASE)
    cache = BASE / "cache"
    cache.mkdir(exist_ok=True)
    os.environ.update(XDG_CACHE_HOME=str(cache), TORCH_HOME=str(cache / "torch"),
                      CUDA_CACHE_PATH=str(cache), CUDA_CACHE_MAXSIZE="1073741824",
                      TMPDIR=str(cache), HOME=str(BASE))
    seen_paths = set()
    for site in sorted((BASE / "venv").glob("lib*/python*/site-packages")):
        if site.is_dir():
            resolved = str(site.resolve())
            if resolved not in seen_paths:
                seen_paths.add(resolved)
                sys.path.insert(0, str(site))
    if (BASE / "lib").is_dir():
        sys.path.insert(0, str(BASE / "lib"))
    os.environ.update(HF_HUB_OFFLINE="1", HF_HUB_DISABLE_PROGRESS_BARS="1",
                      HF_HOME=str(cache / "hf"), TOKENIZERS_PARALLELISM="false")
    sys.path.insert(0, str(BASE))
    if arg == "--start":
        return launch()
    if arg == "--serve":
        return serve()
    if arg == "--check":
        backend = (BASE / "backend").read_text()
        recognize = load_backend(backend)
        peer, client = socket.socketpair()
        with peer, client:
            recognize(b"", peer)
        actual(backend)
        return
    if path and os.getenv("BABRY_OCR_BACKGROUND") == "0":
        peer, client = socket.socketpair()
        with peer, client:
            return infer((BASE / "backend").read_text(), None, Path(path).read_bytes(), peer)[2]
    return request(path)


if __name__ == "__main__":
    try:
        result = main()
        if result is not None:
            if sys.argv[1] == "--warm" and result.get("error"):
                sys.exit(result["error"])
            print(json.dumps(result, ensure_ascii=False))
    except Exception as exc:
        sys.exit(f"OCR: {exc}")
