#!/usr/bin/env -S python3 -I
"""Babry Translate v1 adapter supporting local NLLB-200, Ollama, Bing, and Google."""
import fcntl
import http.cookiejar
import json
import os
from pathlib import Path
import re
import select
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

BASE = Path(__file__).resolve().parent
PROTOCOL = "babry-translate/v1"
BROWSER_UA = (
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)

NLLB_LANG_MAP = {
    "zh-CN": "zho_Hans",
    "zh": "zho_Hans",
    "zh-Hans": "zho_Hans",
    "zh-TW": "zho_Hant",
    "zh-Hant": "zho_Hant",
    "en": "eng_Latn",
    "ja": "jpn_Jpan",
    "ko": "kor_Hang",
    "fr": "fra_Latn",
    "de": "deu_Latn",
    "ru": "rus_Cyrl",
    "es": "spa_Latn",
}

BING_LANG_MAP = {
    "auto": "",
    "zh-CN": "zh-Hans",
    "zh-TW": "zh-Hant",
    "en": "en",
    "ja": "ja",
    "ko": "ko",
    "fr": "fr",
    "de": "de",
    "ru": "ru",
    "es": "es",
}

GOOGLE_LANG_MAP = {
    "auto": "auto",
    "zh-CN": "zh-CN",
    "zh-TW": "zh-TW",
    "en": "en",
    "ja": "ja",
    "ko": "ko",
    "fr": "fr",
    "de": "de",
    "ru": "ru",
    "es": "es",
}

LANG_DISPLAY = {
    "auto": "auto-detected source language",
    "zh-CN": "Simplified Chinese",
    "zh-TW": "Traditional Chinese",
    "en": "English",
    "ja": "Japanese",
    "ko": "Korean",
    "fr": "French",
    "de": "German",
    "ru": "Russian",
    "es": "Spanish",
}

_bing_token = {"value": "", "expires": 0.0}


def response_ok(text, target_lang, detected=None):
    return {
        "protocol": PROTOCOL,
        "version": 1,
        "text": text,
        "detected_source_lang": detected,
        "target_lang": target_lang,
        "error": None,
    }


def response_err(message, target_lang=""):
    return {
        "protocol": PROTOCOL,
        "version": 1,
        "text": "",
        "detected_source_lang": None,
        "target_lang": target_lang,
        "error": str(message),
    }


def detect_simple_source(text):
    cjk = sum(1 for ch in text if "\u4e00" <= ch <= "\u9fff")
    jp = sum(1 for ch in text if "\u3040" <= ch <= "\u30ff")
    ko = sum(1 for ch in text if "\uac00" <= ch <= "\ud7af")
    if jp > 0:
        return "ja"
    if ko > 0:
        return "ko"
    if cjk > max(1, len(text) // 10):
        return "zh-CN"
    return "en"


def engine_id():
    marker = BASE / ".babry-translate"
    if marker.is_file():
        return marker.read_text(encoding="utf-8").strip()
    return BASE.name


def load_settings():
    path = BASE / "settings.json"
    if path.is_file():
        return json.loads(path.read_text(encoding="utf-8"))
    return {}


def _normalize_lang(code):
    if not isinstance(code, str):
        return None
    mapping = {
        "zh-Hans": "zh-CN",
        "zh-Hant": "zh-TW",
    }
    return mapping.get(code, code)


def parse_google_payload(data, target_lang):
    chunks = []
    for seg in (data[0] or []):
        if seg and seg[0]:
            chunks.append(seg[0])
    detected = data[2] if len(data) > 2 and isinstance(data[2], str) else None
    return response_ok("".join(chunks), target_lang, _normalize_lang(detected))


def parse_google_batchexecute(raw, target_lang):
    parsed = None
    for line in raw.splitlines():
        line = line.strip()
        if not line.startswith("["):
            continue
        try:
            envelope = json.loads(line)
        except json.JSONDecodeError:
            continue
        if not isinstance(envelope, list):
            continue
        for item in envelope:
            if (
                isinstance(item, list)
                and len(item) >= 3
                and item[0] == "wrb.fr"
                and item[1] == "MkEWBc"
                and isinstance(item[2], str)
            ):
                parsed = json.loads(item[2])
                break
        if parsed is not None:
            break
    if not isinstance(parsed, list) or len(parsed) < 2:
        raise RuntimeError("Google 翻译返回了无效响应")
    detected = None
    if isinstance(parsed[0], list) and len(parsed[0]) > 2 and isinstance(parsed[0][2], str):
        detected = parsed[0][2]
    elif isinstance(parsed[1], list) and len(parsed[1]) > 3 and isinstance(parsed[1][3], str):
        detected = parsed[1][3]
    out = []
    try:
        segs = parsed[1][0][0][5]
    except (IndexError, TypeError):
        segs = []
    for seg in segs or []:
        if not isinstance(seg, list) or not seg or not isinstance(seg[0], str):
            continue
        piece = seg[0]
        need_space = (
            len(seg) > 2
            and seg[2] is True
            and out
            and not out[-1].endswith((" ", "\t", "\n", "\r"))
            and piece
            and not piece.startswith((" ", "\t", "\n", "\r"))
        )
        if need_space:
            out.append(" ")
        out.append(piece)
    if not out:
        raise RuntimeError("Google 翻译响应缺少译文")
    return response_ok("".join(out), target_lang, _normalize_lang(detected))


def _translate_google_batchexecute(text, sl, tl):
    inner = json.dumps([[text, sl, tl, True], [None]])
    outer = json.dumps([[["MkEWBc", inner, None, "generic"]]])
    body = urllib.parse.urlencode({"f.req": outer}).encode("utf-8")
    req = urllib.request.Request(
        "https://translate.google.com/_/TranslateWebserverUi/data/batchexecute?rpcids=MkEWBc",
        data=body,
        headers={
            "User-Agent": BROWSER_UA,
            "Content-Type": "application/x-www-form-urlencoded;charset=UTF-8",
            "Origin": "https://translate.google.com",
            "Referer": "https://translate.google.com/",
            "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.8",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=15) as resp:
        raw = resp.read().decode("utf-8")
    return parse_google_batchexecute(raw, tl)


def _translate_google_gtx(text, sl, tl):
    params = urllib.parse.urlencode(
        {"client": "gtx", "sl": sl, "tl": tl, "dt": "t", "q": text}
    )
    url = f"https://translate.googleapis.com/translate_a/single?{params}"
    req = urllib.request.Request(url, headers={"User-Agent": BROWSER_UA})
    with urllib.request.urlopen(req, timeout=15) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    return parse_google_payload(data, tl)


def translate_google(text, source_lang, target_lang):
    sl = GOOGLE_LANG_MAP.get(source_lang, source_lang)
    tl = GOOGLE_LANG_MAP.get(target_lang, target_lang)
    try:
        res = _translate_google_batchexecute(text, sl, tl)
        res["target_lang"] = target_lang
        return res
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError, RuntimeError):
        res = _translate_google_gtx(text, sl, tl)
        res["target_lang"] = target_lang
        return res


def _session_cache_path():
    return BASE / ".session.json"


def _load_bing_session():
    path = _session_cache_path()
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    if (
        isinstance(data, dict)
        and data.get("expires", 0) > time.time()
        and all(data.get(k) for k in ("origin", "ig", "iid", "key", "token"))
    ):
        return data
    return None


def _save_bing_session(session):
    path = _session_cache_path()
    tmp = path.with_suffix(".tmp")
    try:
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(session, f)
        os.replace(tmp, path)
    except OSError:
        try:
            tmp.unlink()
        except OSError:
            pass


def _clear_bing_session():
    try:
        _session_cache_path().unlink()
    except OSError:
        pass


def bing_web_session(force_refresh=False):
    if not force_refresh:
        cached = _load_bing_session()
        if cached is not None:
            return cached
    last_err = None
    for host in ("https://cn.bing.com", "https://www.bing.com"):
        try:
            cj = http.cookiejar.CookieJar()
            opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(cj))
            req = urllib.request.Request(
                f"{host}/translator",
                headers={
                    "User-Agent": BROWSER_UA,
                    "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.8",
                },
            )
            with opener.open(req, timeout=10) as resp:
                html = resp.read().decode("utf-8", "replace")
                final_url = resp.geturl()
            ig = re.search(r'IG:"([^"]+)"', html)
            iid = re.search(r'data-iid="([^"]+)"', html)
            params = re.search(r'params_AbusePreventionHelper\s*=\s*\[(\d+),"([^"]+)"', html)
            if not ig or not params:
                last_err = RuntimeError("无法解析 Bing 翻译会话参数")
                continue
            parts = urllib.parse.urlsplit(final_url)
            origin = f"{parts.scheme}://{parts.netloc}"
            cookies = "; ".join(f"{c.name}={c.value}" for c in cj)
            session = {
                "origin": origin,
                "ig": ig.group(1),
                "iid": iid.group(1) if iid else "translator.5028",
                "key": params.group(1),
                "token": params.group(2),
                "cookies": cookies,
                "expires": time.time() + 480.0,
            }
            _save_bing_session(session)
            return session
        except Exception as exc:
            last_err = exc
    raise RuntimeError(f"无法获取 Bing 翻译会话: {last_err}")


def parse_bing_payload(data, target_lang):
    if isinstance(data, dict) and data.get("statusCode"):
        msg = data.get("errorMessage") or f"HTTP {data.get('statusCode')}"
        raise RuntimeError(f"Bing 翻译错误: {msg}")
    if not isinstance(data, list) or not data:
        raise RuntimeError("Bing 返回了空响应")
    item = data[0]
    detected = (item.get("detectedLanguage") or {}).get("language")
    translations = item.get("translations") or []
    if not translations:
        raise RuntimeError("Bing 响应缺少译文")
    return response_ok(translations[0].get("text", ""), target_lang, _normalize_lang(detected))


def _call_bing_ttranslatev3(session, text, sl, tl):
    origin = session["origin"]
    url = (
        f"{origin}/ttranslatev3?isVertical=1"
        f"&IG={urllib.parse.quote(session['ig'])}"
        f"&IID={urllib.parse.quote(session['iid'])}.1"
    )
    body = urllib.parse.urlencode(
        {
            "fromLang": sl if sl else "auto-detect",
            "text": text,
            "to": tl,
            "token": session["token"],
            "key": session["key"],
        }
    ).encode("utf-8")
    headers = {
        "User-Agent": BROWSER_UA,
        "Content-Type": "application/x-www-form-urlencoded",
        "Origin": origin,
        "Referer": f"{origin}/translator",
    }
    if session.get("cookies"):
        headers["Cookie"] = session["cookies"]
    req = urllib.request.Request(url, data=body, headers=headers, method="POST")
    with urllib.request.urlopen(req, timeout=15) as resp:
        return json.loads(resp.read().decode("utf-8"))


def translate_bing(text, source_lang, target_lang):
    sl = BING_LANG_MAP.get(source_lang, source_lang)
    tl = BING_LANG_MAP.get(target_lang, target_lang)
    for attempt in range(2):
        session = bing_web_session(force_refresh=(attempt > 0))
        try:
            data = _call_bing_ttranslatev3(session, text, sl, tl)
            return parse_bing_payload(data, target_lang)
        except (urllib.error.URLError, json.JSONDecodeError, RuntimeError):
            _clear_bing_session()
            if attempt == 1:
                raise


def translate_ollama(text, source_lang, target_lang):
    cfg = load_settings()
    base_url = str(cfg.get("url", "http://127.0.0.1:11434")).rstrip("/")
    model = str(cfg.get("model", "qwen2.5:3b")).strip() or "qwen2.5:3b"
    api_key = str(cfg.get("api_key", "")).strip()
    src_name = LANG_DISPLAY.get(source_lang, source_lang)
    dst_name = LANG_DISPLAY.get(target_lang, target_lang)
    prompt = (
        f"Translate the following text from {src_name} to {dst_name}. "
        "Output ONLY the translated text without explanation or quotes.\n\n"
        f"{text}"
    )
    if base_url.endswith("/v1") or cfg.get("api_style") == "openai":
        endpoint = base_url if base_url.endswith("/chat/completions") else f"{base_url}/chat/completions"
        payload = {
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "stream": False,
        }
        headers = {"Content-Type": "application/json"}
        if api_key:
            headers["Authorization"] = f"Bearer {api_key}"
        req = urllib.request.Request(
            endpoint, data=json.dumps(payload).encode("utf-8"), headers=headers, method="POST"
        )
        with urllib.request.urlopen(req, timeout=60) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        content = data["choices"][0]["message"]["content"].strip()
        return response_ok(content, target_lang)

    endpoint = f"{base_url}/api/chat"
    payload = {
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "stream": False,
    }
    req = urllib.request.Request(
        endpoint,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=60) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    content = (data.get("message") or {}).get("content", "").strip()
    return response_ok(content, target_lang)


def _inject_local_site_packages():
    candidates = []
    target_dir = BASE / "site-packages"
    if target_dir.is_dir():
        candidates.append(target_dir)
    venv_lib = BASE / "venv/lib"
    if venv_lib.is_dir():
        for sp in sorted(venv_lib.glob("python*/site-packages")):
            if sp.is_dir():
                candidates.append(sp)
    for path in reversed(candidates):
        s = str(path)
        if s not in sys.path:
            sys.path.insert(0, s)


def load_nllb():
    _inject_local_site_packages()
    import ctranslate2
    import sentencepiece as spm

    model_dir = BASE / "model"
    sp_path = model_dir / "sentencepiece.bpe.model"
    if not sp_path.is_file():
        raise RuntimeError("缺少 NLLB tokenizer 文件，请重新安装模型")
    sp = spm.SentencePieceProcessor(model_file=str(sp_path))
    translator = ctranslate2.Translator(
        str(model_dir),
        device="cpu",
        inter_threads=1,
        intra_threads=min(6, os.cpu_count() or 1),
    )

    def run_once(text, source_lang, target_lang):
        detected = None
        src = source_lang
        if src == "auto":
            detected = detect_simple_source(text)
            src = detected
        src_code = NLLB_LANG_MAP.get(src, "eng_Latn")
        dst_code = NLLB_LANG_MAP.get(target_lang, "zho_Hans")
        lines = text.splitlines() or [text]
        out_lines = []
        for line in lines:
            if not line.strip():
                out_lines.append("")
                continue
            tokens = [src_code] + sp.encode(line, out_type=str) + ["</s>"]
            results = translator.translate_batch(
                [tokens],
                target_prefix=[[dst_code]],
                max_decoding_length=512,
                beam_size=2,
            )
            hyp = results[0].hypotheses[0]
            if hyp and hyp[0] == dst_code:
                hyp = hyp[1:]
            out_lines.append(sp.decode(hyp))
        return response_ok("\n".join(out_lines), target_lang, detected)

    return run_once


def serve_nllb():
    lock_file = open(BASE / "worker.lock", "a+")
    try:
        fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        return
    sock_path = BASE / "worker.sock"
    ready_path = BASE / "worker.ready"
    err_path = BASE / "worker.error"
    if sock_path.exists():
        sock_path.unlink()
    if ready_path.exists():
        ready_path.unlink()
    if err_path.exists():
        err_path.unlink()

    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(str(sock_path))
    os.chmod(sock_path, 0o600)
    srv.listen(4)
    try:
        runner = load_nllb()
        ready_path.write_text("ok", encoding="utf-8")
    except Exception as exc:
        err_path.write_text(str(exc), encoding="utf-8")
        srv.close()
        if sock_path.exists():
            sock_path.unlink()
        return

    try:
        while True:
            conn, _ = srv.accept()
            with conn:
                chunks = []
                while True:
                    r, _, _ = select.select([conn], [], [], 10.0)
                    if not r:
                        break
                    data = conn.recv(65536)
                    if not data:
                        break
                    chunks.append(data)
                raw = b"".join(chunks).decode("utf-8", errors="replace").strip()
                if raw == "stop":
                    break
                if not raw:
                    continue
                try:
                    req = json.loads(raw)
                    res = runner(
                        req.get("text", ""),
                        req.get("source_lang", "auto"),
                        req.get("target_lang", "zh-CN"),
                    )
                except Exception as exc:
                    res = response_err(exc)
                conn.sendall(json.dumps(res, ensure_ascii=False).encode("utf-8"))
    finally:
        srv.close()
        for p in (sock_path, ready_path):
            if p.exists():
                p.unlink()


def call_nllb_worker(text, source_lang, target_lang):
    sock_path = BASE / "worker.sock"
    if not sock_path.exists():
        return load_nllb()(text, source_lang, target_lang)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
        conn.settimeout(30.0)
        conn.connect(str(sock_path))
        payload = json.dumps(
            {
                "protocol": PROTOCOL,
                "version": 1,
                "action": "translate",
                "text": text,
                "source_lang": source_lang,
                "target_lang": target_lang,
            },
            ensure_ascii=False,
        ).encode("utf-8")
        conn.sendall(payload)
        conn.shutdown(socket.SHUT_WR)
        buf = []
        while True:
            chunk = conn.recv(65536)
            if not chunk:
                break
            buf.append(chunk)
    return json.loads(b"".join(buf).decode("utf-8"))


def spawn_worker():
    venv_py = BASE / "venv/bin/python"
    py = str(venv_py) if venv_py.is_file() else sys.executable
    subprocess.Popen(
        [py, str(BASE / "run.py"), "--serve"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )


def handle_request(eng, text, source_lang, target_lang):
    if eng == "google":
        return translate_google(text, source_lang, target_lang)
    if eng == "bing":
        return translate_bing(text, source_lang, target_lang)
    if eng == "ollama":
        return translate_ollama(text, source_lang, target_lang)
    if eng == "nllb-200":
        return call_nllb_worker(text, source_lang, target_lang)
    raise RuntimeError(f"未知翻译引擎: {eng}")


def main():
    if "--start" in sys.argv:
        spawn_worker()
        return
    if "--serve" in sys.argv:
        serve_nllb()
        return

    raw = sys.stdin.read()
    text = raw
    source_lang = os.environ.get("BABRY_TRANSLATE_SOURCE", "auto")
    target_lang = os.environ.get("BABRY_TRANSLATE_TARGET", "zh-CN")
    if raw.lstrip().startswith("{"):
        try:
            payload = json.loads(raw)
            if isinstance(payload, dict) and "text" in payload:
                text = str(payload.get("text", ""))
                source_lang = str(payload.get("source_lang", source_lang))
                target_lang = str(payload.get("target_lang", target_lang))
        except json.JSONDecodeError:
            pass

    if not text.strip():
        print(json.dumps(response_ok("", target_lang), ensure_ascii=False))
        return

    try:
        res = handle_request(engine_id(), text, source_lang, target_lang)
    except urllib.error.HTTPError as exc:
        res = response_err(f"HTTP 错误 {exc.code}: {exc.reason}", target_lang)
    except Exception as exc:
        res = response_err(exc, target_lang)
    print(json.dumps(res, ensure_ascii=False))


if __name__ == "__main__":
    main()
