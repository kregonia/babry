"""PP-OCRv5 Mobile detection and CTC recognition with shared pixel coordinates."""
import json
from pathlib import Path
import select

import cv2
import numpy as np


def onnx_model(path):
    import onnxruntime as ort

    options = ort.SessionOptions()
    options.log_severity_level = 3
    options.intra_op_num_threads = 3
    options.inter_op_num_threads = 1
    session = ort.InferenceSession(str(path / "inference.onnx"), options,
                                   providers=["CPUExecutionProvider"])
    name = session.get_inputs()[0].name
    return lambda pixels: session.run(None, {name: pixels})[0]


def torch_model(path, device, detection):
    import torch
    from transformers import AutoModelForObjectDetection, AutoModelForTextRecognition

    cls = AutoModelForObjectDetection if detection else AutoModelForTextRecognition
    model = cls.from_pretrained(str(path), local_files_only=True,
                                trust_remote_code=False).to(device).eval()

    @torch.inference_mode()
    def predict(pixels):
        batch = torch.from_numpy(np.ascontiguousarray(pixels)).to(device)
        return model(pixel_values=batch)[0].float().cpu().numpy()

    return predict


def regions(image, detect):
    height, width = image.shape[:2]
    scale = min(960 / max(height, width), max(1, 96 / min(height, width)))
    w, h = [max(32, round(n * scale / 32) * 32) for n in (width, height)]
    resized = cv2.resize(image, (w, h)).astype(np.float32) / 255
    resized -= np.array([.485, .456, .406], dtype=np.float32)
    resized /= np.array([.229, .224, .225], dtype=np.float32)
    scores = detect(resized.transpose(2, 0, 1)[None]).reshape(h, w)
    contours, _ = cv2.findContours((scores > .3).astype(np.uint8),
                                    cv2.RETR_LIST, cv2.CHAIN_APPROX_SIMPLE)
    boxes = []
    for contour in contours[:1000]:
        x, y, ww, hh = cv2.boundingRect(contour)
        if min(ww, hh) < 3:
            continue
        area = scores[y:y + hh, x:x + ww]
        if area[area > .3].mean() < .55:
            continue
        # DB detector returns shrunken text regions. Restore a margin before CTC.
        pad = 1.5 * ww * hh / (2 * (ww + hh))
        left = max(0, int((x - pad) * width / w))
        top = max(0, int((y - pad) * height / h))
        right = min(width, round((x + ww + pad) * width / w))
        bottom = min(height, round((y + hh + pad) * height / h))
        if right > left and bottom > top:
            boxes.append((left, top, right, bottom))
    return sorted(boxes, key=lambda b: (b[1] // 8, b[0]))


def line_text(crop, recognize, alphabet):
    height, width = crop.shape[:2]
    w = min(3200, max(1, round(48 * width / height)))
    pixels = np.zeros((48, max(320, w), 3), dtype=np.float32)
    pixels[:, :w] = cv2.resize(crop, (w, 48)).astype(np.float32) / 127.5 - 1
    probs = recognize(pixels.transpose(2, 0, 1)[None])[0]
    indices = probs.argmax(axis=1)
    keep = (indices != 0) & np.r_[True, indices[1:] != indices[:-1]]
    if not keep.any():
        return "", 0.
    text = "".join(alphabet[i] for i in indices[keep]).strip()
    return text, float(probs.max(axis=1)[keep].mean())


def load(device):
    cv2.setNumThreads(1)
    root = Path(__file__).resolve().parent / "model"
    alphabet = json.loads((root / "rec/preprocessor_config.json").read_text())["character_list"]
    if (root / "det/inference.onnx").is_file():
        detect, recognize = (onnx_model(root / part) for part in ("det", "rec"))
    else:
        detect = torch_model(root / "det", device, True)
        recognize = torch_model(root / "rec", device, False)

    def run(data, peer):
        if not data:
            image = np.full((96, 320, 3), 255, dtype=np.uint8)
            regions(image, detect)
            line_text(image, recognize, alphabet)
            return dict(version=1, text="", blocks=[])
        image = cv2.imdecode(np.frombuffer(data, np.uint8), cv2.IMREAD_COLOR)
        if image is None:
            raise ValueError("图片解码失败")
        blocks = []
        for x, y, right, bottom in regions(image, detect):
            if select.select([peer], [], [], 0)[0]:
                break
            text, score = line_text(image[y:bottom, x:right], recognize, alphabet)
            if text and score >= .45:
                blocks.append(dict(text=text, box=[x, y, right-x, bottom-y], confidence=score))
        return dict(version=1, text="\n".join(b["text"] for b in blocks), blocks=blocks)

    return run
