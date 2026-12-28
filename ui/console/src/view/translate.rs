use super::*;
use crate::{
    installer,
    translate_installer::{self, Progress, TranslateEngine},
};
use babry::{
    config::{DEFAULT_LANGUAGES, OcrMirrors, language_label},
    ocr_worker::State,
    translate_worker::Worker,
};
use std::process::Command;

#[derive(Default)]
pub(super) struct TranslateManager {
    pub busy: bool,
    progress: Option<(TranslateEngine, Progress)>,
    pub confirm: Option<usize>,
    env_label: Option<String>,
    probing_env: bool,
    watching: bool,
    observed: Option<(Worker, Result<State, String>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TranslateMirrorKind {
    Pip,
    Hf,
}

impl TranslateMirrorKind {
    fn key(self) -> &'static str {
        match self {
            Self::Pip => "pip",
            Self::Hf => "hf",
        }
    }

    fn field(self) -> &'static str {
        match self {
            Self::Pip => "translate.pip_mirror",
            Self::Hf => "translate.hf_mirror",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Pip => "PyPI 镜像（uv / pip）",
            Self::Hf => "模型镜像（Hugging Face）",
        }
    }

    fn default_hint(self) -> &'static str {
        match self {
            Self::Pip => "沿用环境变量或 uv、pip 的默认源",
            Self::Hf => "沿用环境变量，未设置时使用官方源",
        }
    }

    fn presets(self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        match self {
            Self::Pip => &[
                ("tr-mirror-pip-official", "默认", None),
                (
                    "tr-mirror-pip-tuna",
                    "清华",
                    Some("https://pypi.tuna.tsinghua.edu.cn/simple"),
                ),
                (
                    "tr-mirror-pip-ali",
                    "阿里",
                    Some("https://mirrors.aliyun.com/pypi/simple/"),
                ),
                (
                    "tr-mirror-pip-ustc",
                    "中科大",
                    Some("https://pypi.mirrors.ustc.edu.cn/simple"),
                ),
            ],
            Self::Hf => &[
                ("tr-mirror-hf-official", "默认", None),
                (
                    "tr-mirror-hf-mirror",
                    "HF-Mirror",
                    Some("https://hf-mirror.com"),
                ),
            ],
        }
    }

    fn get(self, mirrors: &OcrMirrors) -> Option<&str> {
        match self {
            Self::Pip => mirrors.pip.as_deref(),
            Self::Hf => mirrors.hf.as_deref(),
        }
    }

    fn set(self, mirrors: &mut OcrMirrors, value: Option<String>) {
        match self {
            Self::Pip => mirrors.pip = value,
            Self::Hf => mirrors.hf = value,
        }
    }
}

fn prompt_custom(name: Option<String>) -> Result<Option<(String, String)>, String> {
    let mut command = Command::new("zenity");
    command.args(["--width=440", "--no-markup"]);
    if let Some(name) = &name {
        command
            .args(["--entry", "--title=重命名翻译引擎", "--text=显示名称"])
            .arg(format!("--entry-text={name}"));
    } else {
        command.args([
            "--forms",
            "--title=添加自定义翻译引擎",
            "--separator=\u{1f}",
            "--text=仅添加可信的 Shell 命令。\n命令从标准输入读取 babry-translate/v1 JSON，\n将 JSON 或纯文本译文写入标准输出。",
            "--add-entry=名称",
            "--add-entry=命令",
        ]);
    }
    let output = command.output().map_err(|_| "添加或重命名需要 zenity")?;
    match output.status.code() {
        Some(1) => return Ok(None),
        Some(0) => (),
        _ => return Err("无法打开翻译编辑窗口".into()),
    }
    let input = String::from_utf8(output.stdout).map_err(|_| "输入不是有效的 UTF-8")?;
    let input = input.trim_end_matches('\n');
    let (title, cmd) = if name.is_some() {
        (input, "")
    } else {
        input.split_once('\u{1f}').ok_or("请填写名称与命令")?
    };
    Ok(Some((title.to_owned(), cmd.to_owned())))
}

fn prompt_ollama(url: String, model: String) -> Result<Option<(String, String)>, String> {
    let output = Command::new("zenity")
        .args([
            "--forms",
            "--width=440",
            "--no-markup",
            "--title=配置 Ollama / OpenAI 兼容服务",
            "--separator=\u{1f}",
            "--text=填写 Ollama 或 OpenAI 兼容服务（/v1）的地址和模型名称。\n留空沿用原值。确认后立即保存，仅保留地址和模型名称。\n手动添加的 API 密钥等其他配置会被覆盖。",
            "--add-entry=服务地址",
            "--add-entry=模型名称",
        ])
        .output()
        .map_err(|_| "配置 Ollama 需要 zenity")?;
    match output.status.code() {
        Some(1) => return Ok(None),
        Some(0) => (),
        _ => return Err("无法打开 Ollama 配置窗口".into()),
    }
    let input = String::from_utf8(output.stdout).map_err(|_| "输入不是有效的 UTF-8")?;
    let (new_url, new_model) = input
        .trim_end_matches('\n')
        .split_once('\u{1f}')
        .ok_or("无法读取服务地址和模型名称")?;
    let u = if new_url.trim().is_empty() {
        url
    } else {
        new_url.trim().to_owned()
    };
    let m = if new_model.trim().is_empty() {
        model
    } else {
        new_model.trim().to_owned()
    };
    Ok(Some((u, m)))
}

fn prompt_mirror(
    kind: TranslateMirrorKind,
    current: Option<String>,
) -> Result<Option<Option<String>>, String> {
    let mut command = Command::new("zenity");
    command
        .args([
            "--width=460",
            "--no-markup",
            "--entry",
            "--title=自定义镜像地址",
        ])
        .arg(format!(
            "--text={}\n请输入以 https:// 开头的地址，留空恢复默认。",
            kind.title()
        ));
    if let Some(url) = &current {
        command.arg(format!("--entry-text={url}"));
    }
    let output = command.output().map_err(|_| "自定义镜像需要 zenity")?;
    match output.status.code() {
        Some(1) => return Ok(None),
        Some(0) => (),
        _ => return Err("无法打开镜像输入窗口".into()),
    }
    let input = String::from_utf8(output.stdout).map_err(|_| "输入不是有效的 UTF-8")?;
    let parsed = OcrMirrors::parse_mirror_url(kind.field(), input.trim_end_matches('\n'))?;
    Ok(Some(parsed))
}

// 常规设置和文本翻译页共用草稿状态。服务名称按实际预设判断，用户可以重命名引擎。
fn auto_translate_hint(p: &Settings) -> String {
    if !p.ocr_enabled_in_draft() {
        return "先启用 OCR，再启用翻译".into();
    }
    if !p.translate_enabled_in_draft() {
        return "启用翻译后生效".into();
    }
    if !p.draft.translate_auto {
        return match p.draft.after_copy {
            OcrAfterCopy::Keep => "识别后点击结果框中的「译」即可翻译",
            OcrAfterCopy::Close => "如需手动翻译，请将「复制后行为」设为「保留结果」",
        }
        .into();
    }
    let engine = p.draft.translate_catalog.selected().and_then(|e| e.engine);
    let hint = match engine {
        Some(TranslateEngine::Nllb) => "识别后自动在本机翻译全文",
        Some(TranslateEngine::Ollama) => "识别后自动将全文发送至所配置的服务地址",
        Some(TranslateEngine::Bing) => "识别后自动将全文发送至 Bing 翻译",
        Some(TranslateEngine::Google) => "识别后自动将全文发送至 Google 翻译",
        None => "识别后自动将全文交给自定义引擎翻译",
    };
    if p.draft.after_copy == OcrAfterCopy::Close {
        format!("{hint}。首次复制后保留结果，等待译文")
    } else {
        hint.into()
    }
}

fn removal_message(p: &Settings, index: usize) -> String {
    let catalog = &p.draft.translate_catalog;
    let prompt = match catalog.entries[index].engine {
        Some(TranslateEngine::Nllb) => "卸载此翻译引擎并删除其本地模型和缓存？",
        Some(TranslateEngine::Ollama) => "卸载 Babry 的连接脚本并删除配置？外部服务和模型将保留。",
        Some(TranslateEngine::Bing | TranslateEngine::Google) => "卸载此翻译引擎并删除其本地文件？",
        None => "移除此配置？保存后生效，外部程序将保留。",
    };
    if catalog.active == Some(index) && p.translate_enabled_in_draft() {
        format!("{prompt}翻译功能将停用。")
    } else {
        prompt.into()
    }
}

impl Center {
    fn finish_translate(&mut self, result: Result<&str, String>, cx: &mut Context<Self>) {
        self.translate_mgr.busy = false;
        self.translate_mgr.progress = None;
        self.error = result.is_err();
        self.status = result.map_or_else(|e| e, str::to_owned);
        cx.notify();
    }

    fn edit_translate_mirror(&mut self, kind: TranslateMirrorKind, cx: &mut Context<Self>) {
        let Ok(p) = &self.model else { return };
        let current = kind.get(&p.draft.translate_mirrors).map(str::to_owned);
        self.translate_mgr.busy = true;
        self.changed(cx);
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || prompt_mirror(kind, current)).await;
            let _ = this.update(cx, |s, cx| {
                let result = result.and_then(|value| {
                    let Some(url) = value else {
                        return Ok("");
                    };
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    kind.set(&mut p.draft.translate_mirrors, url);
                    Ok("请保存更改")
                });
                s.finish_translate(result, cx);
            });
        })
        .detach();
    }

    pub(super) fn watch_translate_worker(&mut self, cx: &mut Context<Self>) {
        if self.translate_mgr.env_label.is_none() && !self.translate_mgr.probing_env {
            self.translate_mgr.probing_env = true;
            cx.spawn(async move |this, cx| {
                let label = smol::unblock(installer::probe_installer).await;
                let _ = this.update(cx, |s, cx| {
                    s.translate_mgr.env_label = Some(label);
                    s.translate_mgr.probing_env = false;
                    cx.notify();
                });
            })
            .detach();
        }
        if self.translate_mgr.watching {
            return;
        }
        self.translate_mgr.watching = true;
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(worker)) = this.update(cx, |s, _| {
                    if s.page != Page::Translate {
                        s.translate_mgr.watching = false;
                        return None;
                    }
                    Some(
                        s.model
                            .as_ref()
                            .ok()
                            .filter(|p| {
                                p.ocr_enabled_in_draft() && p.draft.translate_enabled != Some(false)
                            })
                            .and_then(|p| p.translate_worker.clone()),
                    )
                }) else {
                    break;
                };
                if let Some(worker) = worker {
                    let probe = worker.clone();
                    let state =
                        smol::unblock(move || probe.state().map_err(|e| e.to_string())).await;
                    let _ = this.update(cx, |s, cx| {
                        let next = Some((worker, state));
                        if !s.translate_mgr.busy && s.translate_mgr.observed != next {
                            s.translate_mgr.observed = next;
                            cx.notify();
                        }
                    });
                } else {
                    let _ = this.update(cx, |s, cx| {
                        if s.translate_mgr.observed.take().is_some() {
                            cx.notify();
                        }
                    });
                }
                smol::Timer::after(std::time::Duration::from_millis(1200)).await;
            }
        })
        .detach();
    }

    pub(super) fn sync_translate_worker(
        &mut self,
        old: Option<Worker>,
        restart: bool,
        cx: &mut Context<Self>,
    ) {
        let new = self
            .model
            .as_ref()
            .ok()
            .and_then(Settings::active_translate_worker);
        let autostart = self.model.as_ref().is_ok_and(Settings::translate_autostart);
        if old == new && !(restart && autostart) {
            return;
        }
        self.translate_mgr.observed = None;
        self.translate_mgr.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || -> std::io::Result<()> {
                if old != new
                    && let Some(w) = old
                {
                    w.stop_managed()?;
                }
                if autostart && let Some(w) = new {
                    w.set(true)?;
                }
                Ok(())
            })
            .await;
            let _ = this.update(cx, |s, cx| {
                s.translate_mgr.busy = false;
                if let Err(e) = result {
                    s.error = true;
                    s.status = format!("翻译后台切换失败：{e}");
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_translate_worker(&mut self, worker: Worker, start: bool, cx: &mut Context<Self>) {
        if self.translate_mgr.busy {
            return;
        }
        let Ok(p) = &self.model else { return };
        if !p.ocr_enabled_in_draft() {
            self.finish_translate(Err("请先启用 OCR，再启动翻译后台".into()), cx);
            return;
        }
        if p.translate_worker_pending() {
            self.finish_translate(Err("请先保存或撤销引擎更改，再切换翻译后台".into()), cx);
            return;
        }
        self.translate_mgr.busy = true;
        self.status = if start {
            "正在启动翻译后台…"
        } else {
            "正在停止翻译后台…"
        }
        .into();
        self.error = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let target = worker.clone();
            let result = smol::unblock(move || {
                target.set(start)?;
                target.state()
            })
            .await;
            let _ = this.update(cx, |s, cx| {
                let result = result.map_err(|e| e.to_string()).and_then(|state| {
                    if (state != State::Stopped) != start {
                        return Err("后台状态发生变化，请重试".into());
                    }
                    s.translate_mgr.observed = Some((worker, Ok(state)));
                    Ok("")
                });
                s.finish_translate(result, cx);
            });
        })
        .detach();
    }

    fn install_translate_engine(&mut self, engine: TranslateEngine, cx: &mut Context<Self>) {
        if self.translate_mgr.busy {
            return;
        }
        let mirrors = self
            .model
            .as_ref()
            .ok()
            .map(|p| p.draft.translate_mirrors.clone())
            .unwrap_or_default();
        self.translate_mgr.busy = true;
        self.translate_mgr.progress = Some((
            engine,
            Progress {
                done: 0,
                total: 0,
                label: "准备安装…".into(),
            },
        ));
        self.changed(cx);
        cx.spawn(async move |this, cx| {
            let (tx, rx) = smol::channel::unbounded();
            let job = smol::unblock(move || {
                translate_installer::install(engine, &mirrors, |p| {
                    let _ = tx.try_send(p);
                })
                .map_err(|e| e.to_string())
            });
            while let Ok(p) = rx.recv().await {
                let _ = this.update(cx, |s, cx| {
                    s.translate_mgr.progress = Some((engine, p));
                    cx.notify();
                });
            }
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                let old = s
                    .model
                    .as_ref()
                    .ok()
                    .and_then(Settings::active_translate_worker);
                let status = result.and_then(|()| {
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    let pending = p.dirty();
                    let ocr_on = p.ocr_enabled_in_draft();
                    if let Some(idx) = p
                        .draft
                        .translate_catalog
                        .entries
                        .iter()
                        .position(|e| e.engine == Some(engine))
                    {
                        p.draft.translate_catalog.active = Some(idx);
                    }
                    p.draft.translate_enabled = Some(ocr_on);
                    if pending {
                        return Ok(if ocr_on {
                            "已安装，请保存更改以启用"
                        } else {
                            "已安装，请保存更改。使用翻译前需先启用 OCR，再启用翻译"
                        });
                    }
                    p.save()?;
                    Ok(if ocr_on {
                        "已安装并启用"
                    } else {
                        "已安装，请先启用 OCR，再启用翻译"
                    })
                });
                let ok = status.is_ok();
                s.finish_translate(status, cx);
                if ok {
                    s.sync_translate_worker(old, false, cx);
                }
            });
        })
        .detach();
    }

    fn remove_translate_engine(&mut self, index: usize, cx: &mut Context<Self>) {
        self.translate_mgr.confirm = None;
        let Ok(p) = &mut self.model else { return };
        let Some(profile) = p.draft.translate_catalog.entries.get(index) else {
            return;
        };
        let engine = profile.engine;
        if engine.is_some() && p.dirty() {
            self.finish_translate(Err("请先保存或撤销更改，再卸载引擎".into()), cx);
            return;
        }
        let Some(engine) = engine else {
            p.draft.remove_translate(index);
            self.finish_translate(Ok("保存更改后将移除此配置"), cx);
            return;
        };
        self.translate_mgr.busy = true;
        self.status = "正在卸载翻译引擎…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = smol::unblock(move || translate_installer::remove(engine))
                .await
                .map_err(|e| e.to_string());
            let _ = this.update(cx, |s, cx| {
                let status = res.and_then(|()| {
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    if p.dirty() {
                        return Err("卸载期间设置已更改，请核对引擎配置和本地文件".to_owned());
                    }
                    if p.draft.translate_catalog.active == Some(index) {
                        p.draft.translate_enabled = Some(false);
                        p.draft.translate_catalog.active = None;
                        if let Err(e) = p.save() {
                            p.revert();
                            return Err(e);
                        }
                    }
                    Ok("已卸载翻译引擎")
                });
                s.finish_translate(status, cx);
            });
        })
        .detach();
    }

    fn edit_translate_profile(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Ok(p) = &self.model else { return };
        let name = index.map(|i| p.draft.translate_catalog.entries[i].name.clone());
        self.translate_mgr.busy = true;
        self.changed(cx);
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || prompt_custom(name)).await;
            let _ = this.update(cx, |s, cx| {
                let res = result.and_then(|val| {
                    let Some((title, cmd)) = val else {
                        return Ok("");
                    };
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    p.draft.translate_catalog.edit(index, &title, &cmd)?;
                    Ok("请保存更改")
                });
                s.finish_translate(res, cx);
            });
        })
        .detach();
    }

    pub(super) fn translate_autostart_row(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let hint = if !p.ocr_enabled_in_draft() {
            "先启用 OCR，再启用翻译"
        } else {
            match p.draft.translate_catalog.selected() {
                None => "选择并启用引擎后生效",
                Some(_) if p.draft.translate_enabled == Some(false) => "启用翻译后生效",
                Some(profile) if profile.engine.is_some_and(|e| !e.supports_daemon()) => {
                    "此引擎按需调用，无需随 Babry 启动"
                }
                Some(profile)
                    if profile.engine.is_none()
                        && p.translate_worker.is_none()
                        && !p.translate_worker_pending() =>
                {
                    "自定义引擎需在配置中填写启停命令"
                }
                Some(_) => "保存后，下次启动 Babry 时生效",
            }
        };
        list_row()
            .child(desc("翻译后台随 Babry 启动", hint, t))
            .child(toggle(
                "tr-autostart",
                p.draft.translate_autostart,
                t,
                cx.listener(|s, _, _, cx| {
                    if let Ok(p) = &mut s.model {
                        p.draft.translate_autostart = !p.draft.translate_autostart;
                    }
                    s.changed(cx);
                }),
            ))
    }

    fn translate_worker_row(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let profile = p.draft.translate_catalog.selected();
        let observed = self
            .translate_mgr
            .observed
            .as_ref()
            .filter(|(w, _)| Some(w) == p.translate_worker.as_ref());
        let (msg, action, color) = if !p.ocr_enabled_in_draft() {
            ("请先启用 OCR".to_owned(), None, t.muted)
        } else if profile.is_none() {
            ("请先安装或选择翻译引擎".to_owned(), None, t.muted)
        } else if p.translate_worker_pending() {
            ("请先保存或撤销引擎更改".to_owned(), None, t.muted)
        } else if profile.is_some_and(|e| e.engine.is_some_and(|eng| !eng.supports_daemon())) {
            ("按需调用（无需常驻后台）".to_owned(), None, t.muted)
        } else if p.translate_worker.is_none() {
            (
                if profile.is_some_and(|e| e.engine.is_none()) {
                    "请配置 start_command、kill_command 和 status_command"
                } else {
                    "请先安装引擎"
                }
                .into(),
                None,
                t.muted,
            )
        } else if p.draft.translate_enabled == Some(false) {
            ("翻译已停用".into(), None, t.muted)
        } else {
            match observed {
                Some((_, Ok(State::Running))) => ("运行中".into(), Some(false), t.green),
                Some((_, Ok(State::Warming))) => ("正在加载模型…".into(), Some(false), t.accent),
                Some((Worker::Builtin(dir), Ok(State::Stopped)))
                    if dir.join("worker.error").is_file() =>
                {
                    ("加载失败，请检查运行库或模型".into(), Some(true), t.warn)
                }
                Some((_, Ok(State::Stopped))) => ("已停止".into(), Some(true), t.muted),
                Some((_, Err(e))) => (e.clone(), None, t.warn),
                None => ("检测中…".into(), None, t.muted),
            }
        };
        let mut line = list_row()
            .gap(px(8.))
            .child(text("翻译后台", 13., t.ink).flex_none())
            .child(text(msg, 12., color).min_w_0().flex_1());
        if !self.translate_mgr.busy
            && let Some(start) = action
            && let Some(worker) = p.translate_worker.clone()
        {
            line = line.child(button(
                "tr-worker",
                if start { "启动" } else { "停止" },
                start,
                t,
                cx.listener(move |s, _, _, cx| {
                    s.toggle_translate_worker(worker.clone(), start, cx)
                }),
            ));
        }
        line
    }

    pub(super) fn translate_rows(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let ocr_on = p.ocr_enabled_in_draft();
        let enabled_row = list_row()
            .child(tile_tinted(Icon::Translate, t.tint, t.on_tint))
            .child(desc(
                "启用翻译",
                p.draft
                    .translate_catalog
                    .selected()
                    .map_or("请先安装或选择翻译引擎", |entry| {
                        entry.name.as_str()
                    })
                    .to_owned(),
                t,
            ))
            .map(|r| {
                if !ocr_on {
                    r.child(text("请先启用 OCR", 12., t.muted).flex_none())
                } else if p.draft.translate_catalog.active.is_some() {
                    r.child(toggle(
                        "tr-enabled",
                        p.draft.translate_enabled.unwrap_or(true),
                        t,
                        cx.listener(|s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.translate_enabled =
                                    Some(!p.draft.translate_enabled.unwrap_or(true));
                            }
                            s.changed(cx);
                        }),
                    ))
                } else {
                    r.child(text("未启用", 12., t.muted))
                }
            });
        let auto_row = list_row()
            .child(desc("识别后自动翻译", auto_translate_hint(p), t))
            .map(|r| {
                if !ocr_on {
                    r.child(text("未生效", 12., t.muted).flex_none())
                } else {
                    r.child(toggle(
                        "tr-auto",
                        p.draft.translate_auto,
                        t,
                        cx.listener(|s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.translate_auto = !p.draft.translate_auto;
                            }
                            s.changed(cx);
                        }),
                    ))
                }
            });
        let targets = DEFAULT_LANGUAGES.iter().take(6);
        let target = p.draft.translate_target_lang.as_str();
        let title = if targets.clone().any(|(code, _)| target == *code) {
            label("默认目标语言", t)
        } else {
            desc(
                "默认目标语言",
                format!("已选 {}", language_label(target)),
                t,
            )
        };
        let target_row = list_row().child(title.min_w(px(82.))).child(
            row()
                .min_w_0()
                .flex_wrap()
                .gap(px(4.))
                .children(targets.map(|(code, _)| {
                    let active = target == *code;
                    let c = (*code).to_owned();
                    hot(format!("tr-lang-{code}"), t)
                        .h(px(24.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(rad_pill())
                        .bg(rgb(if active { t.accent } else { t.control }))
                        .when(!active, |s| s.hover(move |s| s.bg(rgb(t.hover))))
                        .child(text(
                            language_label(code),
                            11.5,
                            if active { t.on_accent } else { t.ink },
                        ))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.translate_target_lang = c.clone();
                            }
                            s.changed(cx);
                        }))
                })),
        );
        col()
            .child(enabled_row)
            .child(divider(t))
            .child(auto_row)
            .child(divider(t))
            .child(target_row)
    }

    fn translate_mirrors_section(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let env_row = list_row()
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(strong("Python 依赖环境", 13., t.ink))
                    .child(text("安装 NLLB-200 需 uv、venv 或 pip", 11.5, t.muted)),
            )
            .child(text(
                self.translate_mgr
                    .env_label
                    .clone()
                    .unwrap_or_else(|| "检测中…".into()),
                12.,
                t.accent,
            ));

        let mirror_row = |kind: TranslateMirrorKind| {
            let current = kind.get(&p.draft.translate_mirrors);
            let presets = kind.presets();
            let is_custom =
                current.is_some_and(|url| !presets.iter().any(|(_, _, val)| *val == Some(url)));
            col()
                .px(px(12.))
                .py(px(8.))
                .gap(px(6.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .child(strong(kind.title(), 13., t.ink))
                                .child(
                                    text(
                                        current.unwrap_or(kind.default_hint()).to_owned(),
                                        11.5,
                                        t.muted,
                                    )
                                    .truncate(),
                                ),
                        )
                        .child(button(
                            format!("tr-mirror-{}-custom", kind.key()),
                            "自定义",
                            is_custom,
                            t,
                            cx.listener(move |s, _, _, cx| s.edit_translate_mirror(kind, cx)),
                        )),
                )
                .child(
                    row().flex_wrap().gap(px(4.)).child(
                        cluster(t).children(presets.iter().map(|&(id, name, val)| {
                            let active = current == val;
                            segment(
                                id,
                                name,
                                active,
                                t,
                                cx.listener(move |s, _, _, cx| {
                                    if let Ok(p) = &mut s.model {
                                        kind.set(
                                            &mut p.draft.translate_mirrors,
                                            val.map(str::to_owned),
                                        );
                                    }
                                    s.changed(cx);
                                }),
                            )
                        })),
                    ),
                )
        };

        section(
            "下载镜像与环境 · 仅用于安装 NLLB-200",
            group(t)
                .child(env_row)
                .child(divider(t))
                .child(mirror_row(TranslateMirrorKind::Pip))
                .child(divider(t))
                .child(mirror_row(TranslateMirrorKind::Hf)),
            t,
        )
    }

    pub(super) fn translate_page(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let ocr_on = p.ocr_enabled_in_draft();
        let catalog = &p.draft.translate_catalog;
        let mut list = group(t);
        for (idx, profile) in catalog.entries.iter().enumerate() {
            let installed = profile.engine.is_none_or(TranslateEngine::installed);
            let selected = catalog.active == Some(idx);
            let recommended = catalog.active.is_none() && idx == 0;
            let builtin = profile.engine.is_some();
            let subtitle = match profile.engine {
                Some(engine) if installed => format!("已安装 · {}", engine.desc()),
                Some(engine) => engine.desc().to_owned(),
                None => profile.kind().to_owned(),
            };
            if idx != 0 {
                list = list.child(divider(t));
            }
            let name = row()
                .gap(px(6.))
                .child(strong(profile.name.clone(), 13., t.ink).min_w_0())
                .when(recommended, |r| {
                    r.child(text("推荐", 11., t.accent).flex_none())
                })
                .when(selected && installed, |r| {
                    r.child(text("已选", 11., t.green).flex_none())
                });
            let mut line = engine_row(col().child(name).child(text(subtitle, 11., t.muted)).when(
                profile.engine == Some(TranslateEngine::Ollama) && installed,
                |c| {
                    let (url, model) = translate_installer::read_ollama_settings();
                    c.child(text(format!("{model} @ {url}"), 11., t.muted))
                },
            ));
            if self.translate_mgr.confirm == Some(idx) {
                line = list_row()
                    .child(
                        text(removal_message(p, idx), 12., t.warn)
                            .min_w_0()
                            .flex_1(),
                    )
                    .child(button(
                        "tr-cancel-remove",
                        "取消",
                        false,
                        t,
                        cx.listener(|s, _, _, cx| {
                            s.translate_mgr.confirm = None;
                            s.changed(cx);
                        }),
                    ))
                    .child(button(
                        "tr-do-remove",
                        if builtin {
                            "确认卸载"
                        } else {
                            "确认移除"
                        },
                        true,
                        t,
                        cx.listener(move |s, _, _, cx| s.remove_translate_engine(idx, cx)),
                    ));
            } else if !self.translate_mgr.busy && self.translate_mgr.confirm.is_none() {
                let mut actions = row().flex_none().gap(px(6.));
                if profile.engine == Some(TranslateEngine::Ollama) && installed {
                    actions = actions.child(button(
                        format!("tr-ollama-cfg-{idx}"),
                        "配置",
                        false,
                        t,
                        cx.listener(|_, _, _, cx| {
                            let (url, model) = translate_installer::read_ollama_settings();
                            cx.spawn(async move |this, cx| {
                                let res = smol::unblock(move || prompt_ollama(url, model)).await;
                                let _ = this.update(cx, |s, cx| {
                                    if let Ok(Some((u, m))) = res {
                                        let r = translate_installer::save_ollama_settings(&u, &m);
                                        s.finish_translate(r.map(|()| "已保存 Ollama 配置"), cx);
                                    } else if let Err(e) = res {
                                        s.finish_translate(Err(e), cx);
                                    }
                                });
                            })
                            .detach();
                        }),
                    ));
                }
                actions = actions.child(button(
                    format!("tr-edit-{idx}"),
                    "重命名",
                    false,
                    t,
                    cx.listener(move |s, _, _, cx| s.edit_translate_profile(Some(idx), cx)),
                ));
                if installed {
                    actions = actions.child(button(
                        format!("tr-del-{idx}"),
                        if builtin { "卸载" } else { "移除" },
                        false,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            s.translate_mgr.confirm = Some(idx);
                            s.changed(cx);
                        }),
                    ));
                    if !selected {
                        actions = actions.child(button(
                            format!("tr-use-{idx}"),
                            "选择",
                            true,
                            t,
                            cx.listener(move |s, _, _, cx| {
                                let mut ocr_active = false;
                                if let Ok(p) = &mut s.model {
                                    ocr_active = p.ocr_enabled_in_draft();
                                    p.draft.translate_catalog.active = Some(idx);
                                    p.draft.translate_enabled = Some(ocr_active);
                                }
                                if ocr_active {
                                    s.changed(cx);
                                } else {
                                    s.error = false;
                                    s.status = "已选择引擎，请先启用 OCR，再启用翻译".into();
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                } else if let Some(engine) = profile.engine {
                    actions = actions.child(button(
                        format!("tr-install-{idx}"),
                        "安装",
                        recommended || selected,
                        t,
                        cx.listener(move |s, _, _, cx| s.install_translate_engine(engine, cx)),
                    ));
                }
                line = line.child(actions);
            }
            list = list.child(line);
            if let Some((engine, step)) = &self.translate_mgr.progress
                && profile.engine == Some(*engine)
            {
                let fraction = step.done as f32 / step.total.max(1) as f32;
                let counter = match step.total {
                    0 | 1 => String::new(),
                    2..=100 => format!(
                        "{}%",
                        (step.done * 100)
                            .checked_div(step.total)
                            .unwrap_or(0)
                            .min(100)
                    ),
                    101..=1000 => format!("{} / {} 个组件", step.done, step.total),
                    _ => format!(
                        "{:.1} / {:.1} MB   {:.1}%",
                        step.done as f64 / 1e6,
                        step.total as f64 / 1e6,
                        100. * fraction
                    ),
                };
                list = list.child(
                    col()
                        .px(px(12.))
                        .pb(px(10.))
                        .gap(px(5.))
                        .child(
                            row()
                                .gap(px(6.))
                                .child(
                                    text(step.label.clone(), 11.5, t.muted)
                                        .flex_1()
                                        .min_w_0()
                                        .truncate(),
                                )
                                .child(strong(counter, 11.5, t.accent)),
                        )
                        .child(
                            div()
                                .h(px(5.))
                                .w_full()
                                .rounded(rad_pill())
                                .bg(rgb(t.control))
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(fraction.clamp(0., 1.)))
                                        .rounded(rad_pill())
                                        .bg(rgb(t.accent)),
                                ),
                        ),
                );
            }
        }
        if !self.translate_mgr.busy && self.translate_mgr.confirm.is_none() {
            list = list.child(divider(t)).child(
                list_row()
                    .child(text("~/.config/babry/translate/", 11.5, t.muted).flex_1())
                    .child(button(
                        "tr-add-custom",
                        "+ 自定义翻译",
                        false,
                        t,
                        cx.listener(|s, _, _, cx| s.edit_translate_profile(None, cx)),
                    )),
            );
        }
        let choices = [
            ("tr-fast", "5 秒", 5000),
            ("tr-mid", "10 秒", 10000),
            ("tr-slow", "30 秒", 30000),
            ("tr-long", "60 秒", 60000),
        ];
        let timeout = list_row()
            .child(timeout_label(
                "翻译超时",
                p.draft.translate_timeout_ms,
                &choices,
                t,
            ))
            .child(
                cluster(t).children(choices.into_iter().map(|(id, name, ms)| {
                    segment(
                        id,
                        name,
                        p.draft.translate_timeout_ms == ms,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.translate_timeout_ms = ms;
                            }
                            s.changed(cx);
                        }),
                    )
                })),
            );

        col()
            .gap(px(10.))
            .when(!ocr_on, |d| {
                d.child(
                    group(t).child(
                        list_row()
                            .child(tile_tinted(Icon::Ocr, t.pink_tint, t.on_pink_tint))
                            .child(desc(
                                "翻译需要启用 OCR",
                                "可以先安装翻译引擎并设置下载镜像",
                                t,
                            ))
                            .child(button(
                                "tr-goto-ocr",
                                "前往文字识别",
                                true,
                                t,
                                cx.listener(|s, _, _, cx| s.switch(Page::Ocr, cx)),
                            )),
                    ),
                )
            })
            .child(
                group(t)
                    .child(self.translate_autostart_row(p, t, cx))
                    .child(divider(t))
                    .child(self.translate_worker_row(p, t, cx)),
            )
            .child(section("翻译引擎", list, t))
            .child(self.translate_mirrors_section(p, t, cx))
            .child(
                group(t)
                    .child(self.translate_rows(p, t, cx))
                    .child(divider(t))
                    .child(timeout),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[ocr]\ncommand = 'ocr'\n[translate]\ncommand = 'cat'\n",
        )
        .unwrap();
        Settings::load(path).unwrap()
    }

    #[test]
    fn hint_follows_draft_availability_and_copy_policy() {
        let mut p = settings();
        p.draft.ocr_enabled = Some(false);
        assert!(auto_translate_hint(&p).contains("启用 OCR"));
        p.draft.ocr_enabled = Some(true);
        p.draft.translate_enabled = Some(false);
        assert_eq!(auto_translate_hint(&p), "启用翻译后生效");
        p.draft.translate_enabled = Some(true);
        p.draft.translate_auto = false;
        assert!(auto_translate_hint(&p).contains("「译」"));
        p.draft.after_copy = OcrAfterCopy::Close;
        assert!(auto_translate_hint(&p).contains("「保留结果」"));
        p.draft.translate_auto = true;
        let hint = auto_translate_hint(&p);
        assert!(hint.contains("自定义引擎") && hint.contains("等待译文"));
    }

    #[test]
    fn renamed_engines_still_identify_the_destination_and_uninstall_scope() {
        let mut p = settings();
        let custom = p.draft.translate_catalog.active.unwrap();
        assert!(removal_message(&p, custom).contains("外部程序将保留"));
        for (engine, destination, files) in [
            (TranslateEngine::Nllb, "本机", "本地模型"),
            (TranslateEngine::Ollama, "服务地址", "外部服务和模型将保留"),
            (TranslateEngine::Bing, "Bing", "本地文件"),
            (TranslateEngine::Google, "Google", "本地文件"),
        ] {
            let catalog = &mut p.draft.translate_catalog;
            let idx = catalog
                .entries
                .iter()
                .position(|e| e.engine == Some(engine))
                .unwrap();
            catalog.entries[idx].name = "已重命名".into();
            catalog.active = Some(idx);
            assert!(auto_translate_hint(&p).contains(destination));
            let prompt = removal_message(&p, idx);
            assert!(prompt.contains(files) && prompt.contains("停用"));
            assert!(!removal_message(&p, custom).contains("停用"));
        }
    }
}
