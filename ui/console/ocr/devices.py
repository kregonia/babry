"""Preflight only. The staged runtime must also pass a real model invocation."""
import ctypes
import os
from pathlib import Path
import subprocess
import sys

ACCELERATORS = ("CUDA", "ROCm", "XPU")
ENGINES = ("paddle-ocr-1.8", "pp-ocrv5-mobile", "tesseract")


def render_node(vendor):
    for node in Path("/sys/class/drm").glob("renderD*"):
        try:
            if (node / "device/vendor").read_text().strip() == vendor:
                if os.access(Path("/dev/dri") / node.name, os.R_OK | os.W_OK):
                    return True
        except OSError:
            continue
    return False


def level_zero_gpu():
    # A driver library can exist even when no GPU is visible to this user.
    ctypes.CDLL("libze_intel_gpu.so.1")
    loader = ctypes.CDLL("libze_loader.so.1")
    count = ctypes.c_uint()
    if loader.zeInit(1) != 0 or loader.zeDriverGet(ctypes.byref(count), None) != 0:
        return False
    drivers = (ctypes.c_void_p * count.value)()
    if loader.zeDriverGet(ctypes.byref(count), drivers) != 0:
        return False
    for handle in drivers:
        devices = ctypes.c_uint()
        if (loader.zeDeviceGet(ctypes.c_void_p(handle), ctypes.byref(devices), None) == 0
                and devices.value):
            return True
    return False


def unavailable(backend, engine):
    if backend == "CUDA":
        try:
            info = subprocess.check_output(
                ["nvidia-smi", "--query-gpu=driver_version,compute_cap,memory.total",
                 "--format=csv,noheader,nounits"], text=True, timeout=4,
                stderr=subprocess.DEVNULL)
            driver, capability, memory = info.splitlines()[0].split(",")
            minimum = 4096 if engine == "paddle-ocr-1.8" else 1024
            if int(driver.split(".")[0]) < 580 or float(capability) < 8 or int(memory) < minimum:
                return "驱动、算力或显存不足"
        except (OSError, ValueError, IndexError, subprocess.SubprocessError):
            return "未检测到 NVIDIA 驱动或显卡"
    elif backend == "ROCm":
        if not render_node("0x1002") or not os.access("/dev/kfd", os.R_OK | os.W_OK):
            return "未检测到可访问的 AMD GPU 和 /dev/kfd"
    elif backend == "XPU":
        if not render_node("0x8086"):
            return "未检测到可访问的 Intel 图形设备"
        try:
            if not level_zero_gpu():
                return "Level Zero 未发现可用 GPU"
        except (OSError, AttributeError):
            return "检测到 Intel 显卡，缺少 Level Zero GPU 驱动"
    return ""


def choose(engine, requested):
    if engine not in ENGINES or requested not in ("auto", "CPU", *ACCELERATORS):
        raise ValueError("未知的 OCR 引擎或推理设备")
    if requested == "CPU":
        return "CPU", ""
    if engine == "tesseract":
        return "CPU", "此 Tesseract 运行库仅支持 CPU"
    candidates = ACCELERATORS if requested == "auto" else (requested,)
    for candidate in candidates:
        reason = unavailable(candidate, engine)
        if not reason:
            return candidate, ""
    return "CPU", reason if requested != "auto" else "未检测到可用的加速环境"


if __name__ == "__main__":
    result, hint = choose(*sys.argv[1:3])
    print(f"{hint} · 使用 CPU" if hint else f"预计使用 {result} · 安装时验证")
