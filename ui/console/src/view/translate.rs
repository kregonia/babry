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
            Self::Hf => "模型镜像（HuggingFace）",
        }
    }

    fn default_hint(self) -> &'static str {
        match self {
            Self::Pip => "默认（跟随系统 uv/pip 配置或 PyPI 官方源）",
            Self::Hf => "官方源（huggingface.co）",
        }
    }

    fn presets(self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        match self {
            Self::Pip => &[
                ("tr-mirror-pip-official", "官方", None),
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
                ("tr-mirror-hf-official", "官方", None),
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
            "--text=仅添加可信的 Shell 命令。\nBabry 会向 stdin 传入 babry-translate/v1 JSON，\n命令输出 JSON 或纯译文文本。",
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
            "--title=配置 Ollama / OpenAI 兼容端点",
            "--separator=\u{1f}",
            "--text=填写本机服务地址与模型名（支持 Ollama 与 OpenAI /v1 接口）",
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
        .ok_or("请填写地址与模型名")?;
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
            "--text=请输入 {} 的 https:// 镜像地址（留空恢复默认）：",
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
            self.finish_translate(Err("请先开启 OCR 识别，再启动翻译后台".into()), cx);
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
                label: "准备下载".into(),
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
                            "已安装；请先开启 OCR 识别并保存更改后再打开翻译"
                        });
                    }
                    p.save()?;
                    Ok(if ocr_on {
                        "已安装并启用"
                    } else {
                        "已安装；请先开启 OCR 识别后再打开翻译"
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
            self.finish_translate(Err("请先保存或撤销更改，再删除引擎".into()), cx);
            return;
        }
        let Some(engine) = engine else {
            p.draft.remove_translate(index);
            self.finish_translate(Ok("已移除配置，请保存更改"), cx);
            return;
        };
        self.translate_mgr.busy = true;
        self.status = "正在清理翻译引擎和缓存…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = smol::unblock(move || translate_installer::remove(engine))
                .await
                .map_err(|e| e.to_string());
            let _ = this.update(cx, |s, cx| {
                let status = res.and_then(|()| {
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    if p.dirty() {
                        return Err("设置已更改，请保存后再删除".to_owned());
                    }
                    if p.draft.translate_catalog.active == Some(index) {
                        p.draft.translate_enabled = Some(false);
                        p.draft.translate_catalog.active = None;
                        if let Err(e) = p.save() {
                            p.revert();
                            return Err(e);
                        }
                    }
                    Ok("已删除翻译引擎和缓存")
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
            "请先开启 OCR 识别后生效"
        } else {
            match p.draft.translate_catalog.selected() {
                None => "选择并启用引擎后生效",
                Some(_) if p.draft.translate_enabled == Some(false) => "启用翻译后生效",
                Some(profile) if profile.engine.is_some_and(|e| !e.supports_daemon()) => {
                    "当前引擎按需调用，无需常驻后台"
                }
                Some(profile)
                    if profile.engine.is_none()
                        && p.translate_worker.is_none()
                        && !p.translate_worker_pending() =>
                {
                    "自定义引擎需在配置中填写启停命令"
                }
                Some(_) => "下次启动生效，手动启停不影响此项",
            }
        };
        list_row()
            .child(desc("翻译随 Babry 启动", hint, t))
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
            ("需先开启 OCR 识别".to_owned(), None, t.muted)
        } else if profile.is_none() {
            ("选择引擎后可管理后台".to_owned(), None, t.muted)
        } else if p.translate_worker_pending() {
            ("请先保存或撤销引擎更改".to_owned(), None, t.muted)
        } else if profile.is_some_and(|e| e.engine.is_some_and(|eng| !eng.supports_daemon())) {
            ("按需调用（无需常驻后台）".to_owned(), None, t.muted)
        } else if p.translate_worker.is_none() {
            (
                if profile.is_some_and(|e| e.engine.is_none()) {
                    "在配置中填写 start_command 和 kill_command"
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
                Some((_, Ok(State::Warming))) => ("加载模型中…".into(), Some(false), t.accent),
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
            .child(label("翻译后台", t))
            .child(text(msg, 12., color).min_w_0().flex_1().truncate());
        if !self.translate_mgr.busy
            && let Some(start) = action
            && let Some(worker) = p.translate_worker.clone()
        {
            line = line.child(button(
                "tr-worker",
                if start { "启动" } else { "杀死" },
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
                "启用翻译识别",
                p.draft
                    .translate_catalog
                    .selected()
                    .map_or("未配置翻译后端", |entry| entry.name.as_str())
                    .to_owned(),
                t,
            ))
            .map(|r| {
                if !ocr_on {
                    r.child(text("需先开启 OCR", 12., t.muted))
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
            .child(desc(
                "OCR 后自动翻译",
                "关闭后左侧 OCR 框仍显示「译」按钮，点击再翻译",
                t,
            ))
            .map(|r| {
                if !ocr_on {
                    r.child(text("需先开启 OCR", 12., t.muted))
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
        let target_row = list_row().child(label("默认目标语言", t)).child(
            row().flex_wrap().gap(px(4.)).children(
                DEFAULT_LANGUAGES.iter().take(6).map(|(code, _)| {
                    let active = p.draft.translate_target_lang == *code;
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
                }),
            ),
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
                    .child(text(
                        "依赖隔离保存在 ~/.config/babry/translate/",
                        11.5,
                        t.muted,
                    )),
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
            "下载镜像与环境",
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
            let default = catalog.active.is_none() && idx == 0;
            let subtitle = if let Some(engine) = profile.engine {
                if installed {
                    if engine == TranslateEngine::Ollama {
                        let (url, model) = translate_installer::read_ollama_settings();
                        format!("已安装 · {model} @ {url}")
                    } else {
                        format!("已安装 · {}", engine.desc())
                    }
                } else {
                    engine.desc().to_owned()
                }
            } else {
                profile.kind().to_owned()
            };
            if idx != 0 {
                list = list.child(divider(t));
            }
            let name = row()
                .gap(px(6.))
                .child(strong(profile.name.clone(), 13., t.ink).truncate().min_w_0())
                .when(default, |r| {
                    r.child(text("默认", 11., t.accent).flex_none())
                })
                .when(selected && installed, |r| {
                    r.child(text("当前", 11., t.green).flex_none())
                });
            let mut line = list_row().py(px(9.)).gap(px(6.)).child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(name)
                    .child(text(subtitle, 11., t.muted)),
            );
            if self.translate_mgr.confirm == Some(idx) {
                let msg = if profile.engine.is_none() {
                    "仅移除配置，保留外部程序"
                } else {
                    "删除此翻译引擎、模型和全部缓存？"
                };
                line = list_row()
                    .child(text(msg, 12., t.warn).flex_1())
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
                        "确认删除",
                        true,
                        t,
                        cx.listener(move |s, _, _, cx| s.remove_translate_engine(idx, cx)),
                    ));
            } else if !self.translate_mgr.busy && self.translate_mgr.confirm.is_none() {
                if profile.engine == Some(TranslateEngine::Ollama) && installed {
                    line = line.child(button(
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
                                        s.finish_translate(r.map(|()| "已更新 Ollama 配置"), cx);
                                    } else if let Err(e) = res {
                                        s.finish_translate(Err(e), cx);
                                    }
                                });
                            })
                            .detach();
                        }),
                    ));
                }
                line = line.child(button(
                    format!("tr-edit-{idx}"),
                    "改名",
                    false,
                    t,
                    cx.listener(move |s, _, _, cx| s.edit_translate_profile(Some(idx), cx)),
                ));
                if installed {
                    line = line.child(button(
                        format!("tr-del-{idx}"),
                        "删除",
                        false,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            s.translate_mgr.confirm = Some(idx);
                            s.changed(cx);
                        }),
                    ));
                    if !selected {
                        line = line.child(button(
                            format!("tr-use-{idx}"),
                            "使用",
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
                                    s.status =
                                        "已选择引擎；请先开启 OCR 识别后再打开翻译".into();
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                } else if let Some(engine) = profile.engine {
                    line = line.child(button(
                        format!("tr-install-{idx}"),
                        "一键安装",
                        default || selected,
                        t,
                        cx.listener(move |s, _, _, cx| s.install_translate_engine(engine, cx)),
                    ));
                }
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
        let timeout = list_row().child(label("翻译超时", t)).child(
            cluster(t).children(
                [
                    ("tr-fast", "5 秒", 5000),
                    ("tr-mid", "10 秒", 10000),
                    ("tr-slow", "30 秒", 30000),
                    ("tr-long", "60 秒", 60000),
                ]
                .into_iter()
                .map(|(id, name, ms)| {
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
                }),
            ),
        );

        col()
            .gap(px(10.))
            .when(!ocr_on, |d| {
                d.child(
                    group(t).child(
                        list_row()
                            .child(tile_tinted(Icon::Ocr, t.pink_tint, t.on_pink_tint))
                            .child(desc(
                                "需先开启 OCR 识别",
                                "需先开启 OCR 识别后才可打开翻译功能，引擎与镜像可预先配置",
                                t,
                            ))
                            .child(button(
                                "tr-goto-ocr",
                                "前往 OCR 识别",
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
