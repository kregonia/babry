use super::*;
use crate::installer::{self, Device, Engine, Progress};
use babry::{
    config::OcrMirrors,
    ocr_worker::{State, Worker},
};
use std::process::Command;

#[derive(Default)]
pub(super) struct Manager {
    pub busy: bool,
    progress: Option<(Engine, Progress)>,
    pub confirm: Option<usize>,
    pub picker: Option<(Engine, Device)>,
    detection: String,
    env_label: Option<String>,
    probing_env: bool,
    watching: bool,
    observed: Option<(Worker, Result<State, String>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MirrorKind {
    Pip,
    Pytorch,
    Hf,
}

impl MirrorKind {
    fn key(self) -> &'static str {
        match self {
            Self::Pip => "pip",
            Self::Pytorch => "pytorch",
            Self::Hf => "hf",
        }
    }

    fn field(self) -> &'static str {
        match self {
            Self::Pip => "ocr.pip_mirror",
            Self::Pytorch => "ocr.pytorch_mirror",
            Self::Hf => "ocr.hf_mirror",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Pip => "PyPI 镜像（uv / pip）",
            Self::Pytorch => "PyTorch 镜像",
            Self::Hf => "模型镜像（Hugging Face）",
        }
    }

    fn default_hint(self) -> &'static str {
        match self {
            Self::Pip => "沿用 uv 或 pip 配置，未设置时使用 PyPI",
            Self::Pytorch => "官方源（download.pytorch.org）",
            Self::Hf => "优先使用 HF_ENDPOINT，未设置时使用官方源",
        }
    }

    fn presets(self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        match self {
            Self::Pip => &[
                ("mirror-pip-official", "默认", None),
                (
                    "mirror-pip-tuna",
                    "清华",
                    Some("https://pypi.tuna.tsinghua.edu.cn/simple"),
                ),
                (
                    "mirror-pip-ali",
                    "阿里",
                    Some("https://mirrors.aliyun.com/pypi/simple/"),
                ),
                (
                    "mirror-pip-ustc",
                    "中科大",
                    Some("https://pypi.mirrors.ustc.edu.cn/simple"),
                ),
            ],
            Self::Pytorch => &[
                ("mirror-pt-official", "官方", None),
                (
                    "mirror-pt-nju",
                    "南大",
                    Some("https://mirror.nju.edu.cn/pytorch/whl"),
                ),
                (
                    "mirror-pt-sjtu",
                    "交大",
                    Some("https://mirror.sjtu.edu.cn/pytorch-wheels"),
                ),
                (
                    "mirror-pt-ali",
                    "阿里",
                    Some("https://mirrors.aliyun.com/pytorch-wheels"),
                ),
            ],
            Self::Hf => &[
                ("mirror-hf-official", "默认", None),
                ("mirror-hf-mirror", "HF-Mirror", Some("https://hf-mirror.com")),
            ],
        }
    }

    fn get(self, mirrors: &OcrMirrors) -> Option<&str> {
        match self {
            Self::Pip => mirrors.pip.as_deref(),
            Self::Pytorch => mirrors.pytorch.as_deref(),
            Self::Hf => mirrors.hf.as_deref(),
        }
    }

    fn set(self, mirrors: &mut OcrMirrors, value: Option<String>) {
        match self {
            Self::Pip => mirrors.pip = value,
            Self::Pytorch => mirrors.pytorch = value,
            Self::Hf => mirrors.hf = value,
        }
    }
}

fn prompt_mirror(
    kind: MirrorKind,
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

fn prompt(name: Option<String>) -> Result<Option<(String, String)>, String> {
    let mut command = Command::new("zenity");
    command.args(["--width=420", "--no-markup"]);
    if let Some(name) = &name {
        command
            .args(["--entry", "--title=重命名识别引擎", "--text=显示名称"])
            .arg(format!("--entry-text={name}"));
    } else {
        command.args([
            "--forms",
            "--title=添加自定义识别引擎",
            "--separator=\u{1f}",
            "--text=仅添加可信的 Shell 命令。用不加引号的 {image} 表示选区 PNG 文件路径。\n请将纯文本或 babry-ocr/v1 JSON 写入标准输出。",
            "--add-entry=名称",
            "--add-entry=命令",
        ]);
    }
    let output = command.output().map_err(|_| "添加或重命名需要 zenity")?;
    match output.status.code() {
        Some(1) => return Ok(None),
        Some(0) => (),
        _ => return Err("无法打开 OCR 编辑窗口".into()),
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

fn removal_prompt(p: &Settings, index: usize) -> String {
    let catalog = &p.draft.catalog;
    let mut message = if catalog.entries[index].engine.is_some() {
        String::from("卸载此识别引擎并删除其模型、运行库和缓存？")
    } else {
        String::from("移除此配置？保存后生效，外部程序将保留。")
    };
    if catalog.active == Some(index) && p.ocr_enabled_in_draft() {
        message.push_str(if p.translate_enabled_in_draft() {
            "OCR 和翻译将同时停用。"
        } else {
            "OCR 将停用。"
        });
    }
    message
}

impl Center {
    fn finish_ocr(&mut self, result: Result<&str, String>, cx: &mut Context<Self>) {
        self.manager.busy = false;
        self.manager.progress = None;
        self.error = result.is_err();
        self.status = result.map_or_else(|e| e, str::to_owned);
        cx.notify();
    }
    fn edit_profile(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Ok(p) = &self.model else { return };
        let name = index.map(|i| p.draft.catalog.entries[i].name.clone());
        self.manager.busy = true;
        self.changed(cx);
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || prompt(name)).await;
            let _ = this.update(cx, |s, cx| {
                let result = result.and_then(|value| {
                    let Some((name, cmd)) = value else {
                        return Ok("");
                    };
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    p.draft.catalog.edit(index, &name, &cmd)?;
                    Ok("请保存更改")
                });
                s.finish_ocr(result, cx);
            });
        })
        .detach();
    }

    fn edit_mirror(&mut self, kind: MirrorKind, cx: &mut Context<Self>) {
        let Ok(p) = &self.model else { return };
        let current = kind.get(&p.draft.mirrors).map(str::to_owned);
        self.manager.busy = true;
        self.changed(cx);
        cx.spawn(async move |this, cx| {
            let result = smol::unblock(move || prompt_mirror(kind, current)).await;
            let _ = this.update(cx, |s, cx| {
                let result = result.and_then(|value| {
                    let Some(url) = value else {
                        return Ok("");
                    };
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    kind.set(&mut p.draft.mirrors, url);
                    Ok("请保存更改")
                });
                s.finish_ocr(result, cx);
            });
        })
        .detach();
    }

    // Only poll while the OCR page is visible. Probes (including user commands)
    // never block the GPUI event loop, nor do they trigger a restart.
    pub(super) fn watch_worker(&mut self, cx: &mut Context<Self>) {
        if self.manager.env_label.is_none() && !self.manager.probing_env {
            self.manager.probing_env = true;
            cx.spawn(async move |this, cx| {
                let label = smol::unblock(installer::probe_installer).await;
                let _ = this.update(cx, |s, cx| {
                    s.manager.env_label = Some(label);
                    s.manager.probing_env = false;
                    cx.notify();
                });
            })
            .detach();
        }
        if self.manager.watching {
            return;
        }
        self.manager.watching = true;
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(worker)) = this.update(cx, |s, _| {
                    if s.page != Page::Ocr {
                        s.manager.watching = false;
                        return None;
                    }
                    Some(
                        s.model
                            .as_ref()
                            .ok()
                            .filter(|p| p.draft.ocr_enabled != Some(false))
                            .and_then(|p| p.worker.clone()),
                    )
                }) else {
                    break;
                };
                if let Some(worker) = worker {
                    let probe = worker.clone();
                    let state =
                        smol::unblock(move || probe.state().map_err(|e| e.to_string())).await;
                    let _ = this.update(cx, |s, cx| {
                        let observation = Some((worker, state));
                        if !s.manager.busy && observation != s.manager.observed {
                            s.manager.observed = observation;
                            cx.notify();
                        }
                    });
                }
                smol::Timer::after(std::time::Duration::from_millis(1200)).await;
            }
        })
        .detach();
    }

    // After changing the active profile, release the old model before starting
    // its replacement. Installing an inactive engine must not start it.
    pub(super) fn sync_worker(
        &mut self,
        old: Option<Worker>,
        restart: bool,
        cx: &mut Context<Self>,
    ) {
        let new = self.model.as_ref().ok().and_then(Settings::active_worker);
        let autostart = self.model.as_ref().is_ok_and(Settings::autostart);
        // 只改启动偏好时不干预当前进程。切换引擎时才按已保存的偏好预热。
        if old == new && !(restart && autostart) {
            return;
        }
        self.manager.observed = None;
        self.manager.busy = true;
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
                s.manager.busy = false;
                if let Err(e) = result {
                    s.error = true;
                    s.status = format!("OCR 后台切换失败：{e}");
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_worker(&mut self, worker: Worker, start: bool, cx: &mut Context<Self>) {
        if self.manager.busy {
            return;
        }
        let Ok(p) = &self.model else { return };
        if p.worker_pending() {
            self.finish_ocr(Err("请先保存或撤销引擎更改，再切换 OCR 后台".into()), cx);
            return;
        }
        self.manager.busy = true;
        self.status = if start {
            "正在启动 OCR 后台…"
        } else {
            "正在停止 OCR 后台…"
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
                    s.manager.observed = Some((worker, Ok(state)));
                    Ok("")
                });
                s.finish_ocr(result, cx);
            });
        })
        .detach();
    }

    fn worker_row(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let profile = p.draft.catalog.selected();
        let observed = self
            .manager
            .observed
            .as_ref()
            .filter(|(w, _)| Some(w) == p.worker.as_ref());
        let (msg, action, color) = if profile.is_none() {
            ("请先安装或选择识别引擎".to_owned(), None, t.muted)
        } else if p.worker_pending() {
            ("请先保存或撤销引擎更改".to_owned(), None, t.muted)
        } else if p.worker.is_none() {
            (
                if profile.is_some_and(|p| p.engine.is_none()) {
                    "请配置 start_command 和 kill_command"
                } else {
                    "请先安装引擎"
                }
                .into(),
                None,
                t.muted,
            )
        } else if p.draft.ocr_enabled == Some(false) {
            ("OCR 已停用".into(), None, t.muted)
        } else {
            match observed {
                Some((_, Ok(State::Running))) => ("运行中".into(), Some(false), t.green),
                Some((_, Ok(State::Warming))) => ("正在加载模型…".into(), Some(false), t.accent),
                Some((Worker::Builtin(dir), Ok(State::Stopped)))
                    if dir.join("worker.error").is_file() =>
                {
                    ("加载失败，请检查运行库或设备".into(), Some(true), t.warn)
                }
                Some((_, Ok(State::Stopped))) => ("已停止".into(), Some(true), t.muted),
                Some((_, Err(e))) => (e.clone(), None, t.warn),
                None => ("检测中…".into(), None, t.muted),
            }
        };
        let mut line = list_row()
            .gap(px(8.))
            .child(text("OCR 后台", 13., t.ink).flex_none())
            .child(text(msg, 12., color).min_w_0().flex_1());
        if !self.manager.busy
            && let Some(start) = action
            && let Some(worker) = p.worker.clone()
        {
            line = line.child(button(
                "ocr-worker",
                if start { "启动" } else { "停止" },
                start,
                t,
                cx.listener(move |s, _, _, cx| s.toggle_worker(worker.clone(), start, cx)),
            ));
        }
        line
    }
    fn install_engine(&mut self, engine: Engine, device: Device, cx: &mut Context<Self>) {
        let replacing = engine.installed();
        let mirrors = self
            .model
            .as_ref()
            .ok()
            .map(|p| p.draft.mirrors.clone())
            .unwrap_or_default();
        self.manager.picker = None;
        self.manager.busy = true;
        self.manager.progress = Some((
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
                installer::install(engine, device, &mirrors, |step| {
                    let _ = tx.try_send(step);
                })
            });
            while let Ok(step) = rx.recv().await {
                let _ = this.update(cx, |s, cx| {
                    s.manager.progress = Some((engine, step));
                    cx.notify();
                });
            }
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                let old = s.model.as_ref().ok().and_then(Settings::active_worker);
                let status = result.map_err(|e| e.to_string()).and_then(|()| {
                    let p = s.model.as_mut().map_err(|e| e.clone())?;
                    if replacing {
                        return Ok("已更新设备偏好，所选识别引擎不变");
                    }
                    let pending = p.dirty();
                    p.draft.catalog.active = p
                        .draft
                        .catalog
                        .entries
                        .iter()
                        .position(|p| p.engine == Some(engine));
                    p.draft.ocr_enabled = Some(true);
                    if pending {
                        return Ok("已安装，请保存更改以启用");
                    }
                    p.save()?;
                    Ok("已安装并启用")
                });
                let ok = status.is_ok();
                s.finish_ocr(status, cx);
                if ok {
                    let current = s
                        .model
                        .as_ref()
                        .ok()
                        .and_then(|p| p.draft.catalog.selected())
                        .and_then(|p| p.engine);
                    s.sync_worker(old, replacing && current == Some(engine), cx);
                }
            });
        })
        .detach();
    }
    fn remove_profile(&mut self, index: usize, cx: &mut Context<Self>) {
        self.manager.confirm = None;
        let Ok(p) = &mut self.model else { return };
        let engine = p.draft.catalog.entries[index].engine;
        if engine.is_some() && p.dirty() {
            self.finish_ocr(Err("请先保存或撤销更改，再卸载引擎".into()), cx);
            return;
        }
        let Some(engine) = engine else {
            p.draft.remove_ocr(index);
            self.finish_ocr(Ok("保存更改后将移除此配置"), cx);
            return;
        };
        self.manager.busy = true;
        self.status = "正在卸载识别引擎…".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let prepared = smol::unblock(move || installer::Removal::prepare(engine)).await;
            let result = this.update(cx, |s, _| {
                let removal = prepared.map_err(|e| e.to_string())?;
                let p = s.model.as_mut().map_err(|e| e.clone())?;
                if p.dirty() {
                    return Err("设置已更改，请先保存或撤销更改，再卸载引擎".to_owned());
                }
                p.draft.remove_ocr(index);
                if let Err(e) = p.save() {
                    p.revert();
                    return Err(e);
                }
                Ok(removal)
            });
            let status = match result {
                Err(_) => return,
                Ok(Err(e)) => Err(e),
                Ok(Ok(removal)) => smol::unblock(move || removal.finish())
                    .await
                    .map(|()| "已卸载识别引擎并清理缓存")
                    .map_err(|e| e.to_string()),
            };
            let _ = this.update(cx, |s, cx| s.finish_ocr(status, cx));
        })
        .detach();
    }

    pub(super) fn ocr(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let catalog = &p.draft.catalog;
        let mut list = group(t);
        for (i, entry) in catalog.entries.iter().enumerate() {
            let installed = entry.engine.is_none_or(Engine::installed);
            let selected = catalog.active == Some(i);
            let recommended = catalog.active.is_none() && i == 0;
            let builtin = entry.engine.is_some();
            let hint = match entry.engine {
                Some(e) if installed => format!("已安装 · {}", e.runtime_label()),
                Some(Engine::Paddle) => "自动选择设备 · 约 2–9 GB".into(),
                Some(Engine::Mobile) => "轻量识别 · CPU 版约 150 MB".into(),
                Some(Engine::Tesseract) => "简体中文 / 英文 · CPU · 约 12 MB".into(),
                None => entry.kind().to_owned(),
            };
            if i != 0 {
                list = list.child(divider(t));
            }
            let name = row()
                .gap(px(6.))
                .child(strong(entry.name.clone(), 13., t.ink).min_w_0())
                .when(recommended, |r| {
                    r.child(text("推荐", 11., t.accent).flex_none())
                })
                .when(selected && installed, |r| {
                    r.child(text("已选", 11., t.green).flex_none())
                });
            let mut line = engine_row(col().child(name).child(text(hint, 11., t.muted)));
            if self.manager.confirm == Some(i) {
                line = list_row()
                    .child(text(removal_prompt(p, i), 12., t.warn).min_w_0().flex_1())
                    .child(button(
                        "cancel-remove",
                        "取消",
                        false,
                        t,
                        cx.listener(|s, _, _, cx| {
                            s.manager.confirm = None;
                            s.changed(cx)
                        }),
                    ))
                    .child(button(
                        "do-remove",
                        if builtin {
                            "确认卸载"
                        } else {
                            "确认移除"
                        },
                        true,
                        t,
                        cx.listener(move |s, _, _, cx| s.remove_profile(i, cx)),
                    ));
            } else if !self.manager.busy
                && self.manager.confirm.is_none()
                && self.manager.picker.is_none()
            {
                let mut actions = row().flex_none().gap(px(6.));
                if let Some(engine) = entry.engine {
                    actions = actions.child(button(
                        format!("device-{i}"),
                        "设备",
                        false,
                        t,
                        cx.listener(move |s, _, _, cx| s.detect(engine, engine.requested(), cx)),
                    ));
                }
                actions = actions.child(button(
                    format!("edit-{i}"),
                    "重命名",
                    false,
                    t,
                    cx.listener(move |s, _, _, cx| s.edit_profile(Some(i), cx)),
                ));
                if installed {
                    actions = actions.child(button(
                        format!("delete-{i}"),
                        if builtin { "卸载" } else { "移除" },
                        false,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            s.manager.confirm = Some(i);
                            s.changed(cx)
                        }),
                    ));
                    if !selected {
                        actions = actions.child(button(
                            format!("use-{i}"),
                            "选择",
                            true,
                            t,
                            cx.listener(move |s, _, _, cx| {
                                if let Ok(p) = &mut s.model {
                                    p.draft.catalog.active = Some(i);
                                    p.draft.ocr_enabled = Some(true);
                                }
                                s.changed(cx);
                            }),
                        ));
                    }
                } else if let Some(engine) = entry.engine {
                    actions = actions.child(button(
                        format!("install-{i}"),
                        "安装",
                        recommended || selected,
                        t,
                        cx.listener(move |s, _, _, cx| s.install_engine(engine, Device::Auto, cx)),
                    ));
                }
                line = line.child(actions);
            }
            list = list.child(line);
            if let Some((engine, device)) = self.manager.picker
                && entry.engine == Some(engine)
            {
                list = list.child(self.devices(engine, device, installed, t, cx));
            }
            if let Some((engine, step)) = &self.manager.progress
                && entry.engine == Some(*engine)
            {
                let fraction = step.done as f32 / step.total.max(1) as f32;
                let counter = match step.total {
                    0 | 1 => String::new(),
                    2..=1000 => format!("{} / {} 个组件", step.done, step.total),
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
        if !self.manager.busy && self.manager.confirm.is_none() && self.manager.picker.is_none() {
            list = list.child(divider(t)).child(
                list_row()
                    .child(text("~/.config/babry/ocr/", 11.5, t.muted).flex_1())
                    .child(button(
                        "new-ocr",
                        "+ 自定义 OCR",
                        false,
                        t,
                        cx.listener(|s, _, _, cx| s.edit_profile(None, cx)),
                    )),
            );
        }
        let choices = [
            ("fast", "3 秒", 3000),
            ("slow", "30 秒", 30000),
            ("long", "90 秒", 90000),
        ];
        let timeout = list_row()
            .child(timeout_label("识别超时", p.draft.timeout_ms, &choices, t))
            .child(
                cluster(t).children(choices.into_iter().map(|(id, name, ms)| {
                    segment(
                        id,
                        name,
                        p.draft.timeout_ms == ms,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.timeout_ms = ms;
                            }
                            s.changed(cx);
                        }),
                    )
                })),
            );
        col()
            .gap(px(10.))
            .child(
                group(t)
                    .child(self.ocr_autostart_row(p, t, cx))
                    .child(divider(t))
                    .child(self.worker_row(p, t, cx)),
            )
            .child(section("识别引擎 · 推理设备", list, t))
            .child(self.mirrors_section(p, t, cx))
            .child(
                group(t)
                    .child(self.ocr_rows(p, t, cx))
                    .child(divider(t))
                    .child(timeout),
            )
    }

    fn mirrors_section(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let env_row = list_row()
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(strong("Python 依赖环境", 13., t.ink))
                    .child(text("安装 Paddle 系列时可自动下载 uv", 11.5, t.muted)),
            )
            .child(text(
                self.manager
                    .env_label
                    .clone()
                    .unwrap_or_else(|| "检测中…".into()),
                12.,
                t.accent,
            ));

        let mirror_row = |kind: MirrorKind| {
            let current = kind.get(&p.draft.mirrors);
            let presets = kind.presets();
            let is_custom = current.is_some_and(|url| {
                !presets.iter().any(|(_, _, val)| *val == Some(url))
            });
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
                            format!("mirror-{}-custom", kind.key()),
                            "自定义",
                            is_custom,
                            t,
                            cx.listener(move |s, _, _, cx| s.edit_mirror(kind, cx)),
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
                                            &mut p.draft.mirrors,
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
                .child(mirror_row(MirrorKind::Pip))
                .child(divider(t))
                .child(mirror_row(MirrorKind::Pytorch))
                .child(divider(t))
                .child(mirror_row(MirrorKind::Hf)),
            t,
        )
    }
}

impl Center {
    fn detect(&mut self, engine: Engine, device: Device, cx: &mut Context<Self>) {
        self.manager.picker = Some((engine, device));
        self.manager.detection = "正在检测设备和驱动…".into();
        self.changed(cx);
        cx.spawn(async move |this, cx| {
            let message = smol::unblock(move || device.probe(engine)).await;
            let _ = this.update(cx, |s, cx| {
                if s.manager.picker == Some((engine, device)) {
                    s.manager.detection = message;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn devices(
        &self,
        engine: Engine,
        selected: Device,
        installed: bool,
        t: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let mut panel = col().bg(rgb(t.paper)).px(px(12.)).py(px(9.)).gap(px(6.));
        let reason = engine.reason();
        if installed {
            panel = panel.child(text(
                format!(
                    "首选设备：{} · {}",
                    engine.requested().title(),
                    engine.runtime_label()
                ),
                12.,
                t.ink,
            ));
            if !reason.is_empty() {
                panel = panel.child(text(reason, 11.5, t.warn));
            }
        }
        let choices = row()
            .flex_wrap()
            .gap(px(5.))
            .children(Device::ALL.into_iter().map(|device| {
                let on = device == selected;
                hot(format!("device-{}", device.key()), t)
                    .flex()
                    .items_center()
                    .rounded(rad_pill())
                    .gap(px(5.))
                    .px(px(7.))
                    .h(px(28.))
                    .bg(rgb(if on { t.tint } else { t.control }))
                    .child(
                        div()
                            .size(px(11.))
                            .rounded(rad_pill())
                            .border_1()
                            .border_color(rgb(if on { t.accent } else { t.muted }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(on, |d| {
                                d.child(div().rounded(rad_pill()).size(px(7.)).bg(rgb(t.accent)))
                            }),
                    )
                    .child(
                        text(device.title(), 12., if on { t.on_tint } else { t.ink })
                            .whitespace_nowrap(),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.detect(engine, device, cx)))
            }));
        let hint = match engine {
            Engine::Paddle | Engine::Mobile if selected == Device::Rocm => {
                "ROCm 运行库约 6.2 GB，安装前请预留足够空间"
            }
            Engine::Mobile => "CPU 使用 ONNX Runtime，GPU 需要额外下载数 GB 的 PyTorch 运行库",
            Engine::Paddle if selected == Device::Auto => {
                "依次检测 CUDA、ROCm 和 XPU，均不可用时使用 CPU"
            }
            Engine::Paddle if selected == Device::Cpu => "使用 CPU 识别，无需 GPU",
            Engine::Paddle => "仅尝试所选加速设备，不可用时改用 CPU",
            Engine::Tesseract => "此版本仅支持 CPU，选择 GPU 也不会下载额外运行库",
        };
        panel
            .child(strong("推理设备", 12., t.ink))
            .child(choices)
            .child(text(self.manager.detection.clone(), 12., t.accent))
            .child(text(hint, 11.5, t.muted))
            .child(
                row()
                    .gap(px(6.))
                    .child(button(
                        "probe",
                        "重新检测",
                        false,
                        t,
                        cx.listener(move |s, _, _, cx| s.detect(engine, selected, cx)),
                    ))
                    .child(div().flex_1())
                    .child(button(
                        "close-picker",
                        "取消",
                        false,
                        t,
                        cx.listener(|s, _, _, cx| {
                            s.manager.picker = None;
                            s.changed(cx);
                        }),
                    ))
                    .child(button(
                        "install-device",
                        if installed { "应用设备" } else { "安装" },
                        true,
                        t,
                        cx.listener(move |s, _, _, cx| s.install_engine(engine, selected, cx)),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_warns_only_about_enabled_features_using_this_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[ocr]\ncommand = 'read'\n[translate]\ncommand = 'cat'\n",
        )
        .unwrap();
        let mut p = Settings::load(path).unwrap();
        let custom = p.draft.catalog.active.unwrap();
        let message = removal_prompt(&p, custom);
        assert!(message.contains("保存后生效") && message.contains("外部程序将保留"));
        assert!(message.contains("OCR 和翻译将同时停用"));

        let other = removal_prompt(&p, 0);
        assert!(other.contains("卸载") && !other.contains("停用"));
        p.draft.catalog.active = Some(0);
        p.draft.translate_enabled = Some(false);
        assert!(removal_prompt(&p, 0).contains("OCR 将停用"));
        p.draft.ocr_enabled = Some(false);
        assert!(!removal_prompt(&p, 0).contains("停用"));
    }
}
