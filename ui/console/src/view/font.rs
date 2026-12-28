use super::*;
use babry::font::{self, SystemFont};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FontSlot {
    En,
    Zh,
}

impl FontSlot {
    fn key(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Zh => "zh",
        }
    }

    fn scope_label(self) -> &'static str {
        match self {
            Self::En => "英文字体",
            Self::Zh => "中文字体",
        }
    }
}

#[derive(Default)]
pub(super) struct FontPicker {
    pub picker: Option<FontSlot>,
    pub all_fonts: bool,
    pub query: String,
    loading: bool,
    en_list: Option<Vec<SystemFont>>,
    zh_list: Option<Vec<SystemFont>>,
    all_list: Option<Vec<SystemFont>>,
}

impl FontPicker {
    fn cached(&self, slot: FontSlot, all: bool) -> Option<&[SystemFont]> {
        if all {
            self.all_list.as_deref()
        } else {
            match slot {
                FontSlot::En => self.en_list.as_deref(),
                FontSlot::Zh => self.zh_list.as_deref(),
            }
        }
    }

    fn set_cached(&mut self, slot: FontSlot, all: bool, fonts: Vec<SystemFont>) {
        if all {
            self.all_list = Some(fonts);
        } else {
            match slot {
                FontSlot::En => self.en_list = Some(fonts),
                FontSlot::Zh => self.zh_list = Some(fonts),
            }
        }
    }

    pub(super) fn close(&mut self) {
        self.picker = None;
        self.query.clear();
    }
}

impl Center {
    fn load_font_list(&mut self, slot: FontSlot, all: bool, cx: &mut Context<Self>) {
        if self.font.cached(slot, all).is_some() {
            self.font.loading = false;
            cx.notify();
            return;
        }
        self.font.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let list = smol::unblock(move || {
                if all {
                    font::list_all_fonts()
                } else {
                    match slot {
                        FontSlot::En => font::list_en_fonts(),
                        FontSlot::Zh => font::list_zh_fonts(),
                    }
                }
            })
            .await;
            let _ = this.update(cx, |s, cx| {
                s.font.set_cached(slot, all, list);
                s.font.loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_font_picker(&mut self, slot: FontSlot, cx: &mut Context<Self>) {
        if self.font.picker == Some(slot) {
            self.font.close();
            cx.notify();
            return;
        }
        self.font.picker = Some(slot);
        self.font.all_fonts = false;
        self.font.query.clear();
        self.load_font_list(slot, false, cx);
    }

    pub(super) fn close_font_picker(&mut self, cx: &mut Context<Self>) {
        if self.font.picker.is_some() {
            self.font.close();
            cx.notify();
        }
    }

    fn refresh_font_lists(&mut self, cx: &mut Context<Self>) {
        self.font.en_list = None;
        self.font.zh_list = None;
        self.font.all_list = None;
        if let Some(slot) = self.font.picker {
            let all = self.font.all_fonts;
            self.load_font_list(slot, all, cx);
        }
    }

    fn set_font_scope(&mut self, all: bool, cx: &mut Context<Self>) {
        self.font.all_fonts = all;
        if let Some(slot) = self.font.picker {
            self.load_font_list(slot, all, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn handle_font_key(
        &mut self,
        e: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.font.picker.is_none() {
            return false;
        }
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return false;
        }
        match e.keystroke.key.as_str() {
            "escape" => {
                self.close_font_picker(cx);
                true
            }
            "backspace" => {
                if !self.font.query.is_empty() {
                    self.font.query.pop();
                    cx.notify();
                }
                true
            }
            _ => {
                if let Some(ch) = e.keystroke.key_char.as_deref()
                    && !ch.is_empty()
                    && !ch.chars().any(char::is_control)
                {
                    self.font.query.push_str(ch);
                    cx.notify();
                    true
                } else {
                    false
                }
            }
        }
    }

    fn set_font_choice(&mut self, slot: FontSlot, value: Option<String>, cx: &mut Context<Self>) {
        if let Ok(p) = &mut self.model {
            match slot {
                FontSlot::En => p.draft.font.en = value,
                FontSlot::Zh => p.draft.font.zh = value,
            }
        }
        self.changed(cx);
    }

    fn font_row(
        &self,
        slot: FontSlot,
        current: Option<&str>,
        t: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let open = self.font.picker == Some(slot);
        let key = slot.key();
        let (title, icon_bg, icon_fg) = match slot {
            FontSlot::En => ("英文字体", t.tint, t.on_tint),
            FontSlot::Zh => ("中文字体", t.pink_tint, t.on_pink_tint),
        };
        list_row()
            .child(tile_tinted(Icon::Type, icon_bg, icon_fg))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(strong(title, 13., t.ink))
                    .child(
                        text(current.unwrap_or("跟随系统").to_owned(), 11.5, t.muted).truncate(),
                    ),
            )
            .when(current.is_some(), |r| {
                r.child(button(
                    format!("font-{key}-reset"),
                    "跟随系统",
                    false,
                    t,
                    cx.listener(move |s, _, _, cx| s.set_font_choice(slot, None, cx)),
                ))
            })
            .child(button(
                format!("font-{key}-pick"),
                if open { "收起" } else { "选择字体" },
                open,
                t,
                cx.listener(move |s, _, _, cx| s.toggle_font_picker(slot, cx)),
            ))
    }

    fn font_picker_panel(
        &self,
        slot: FontSlot,
        current: Option<&str>,
        t: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let query = self.font.query.trim().to_ascii_lowercase();
        let list = self.font.cached(slot, self.font.all_fonts);
        let filtered: Vec<&SystemFont> = list
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        if query.is_empty() {
                            return true;
                        }
                        item.family.to_ascii_lowercase().contains(&query)
                            || item
                                .zh_name
                                .as_deref()
                                .is_some_and(|zh| zh.to_ascii_lowercase().contains(&query))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let search_box = row()
            .flex_1()
            .min_w_0()
            .h(px(26.))
            .px(px(10.))
            .gap(px(6.))
            .rounded(rad_pill())
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.line))
            .child(
                text(
                    if self.font.query.is_empty() {
                        "输入字体名称筛选…".to_owned()
                    } else {
                        self.font.query.clone()
                    },
                    11.5,
                    if self.font.query.is_empty() {
                        t.muted
                    } else {
                        t.ink
                    },
                )
                .min_w_0()
                .flex_1()
                .truncate(),
            )
            .when(!self.font.query.is_empty(), |r| {
                r.child(icon_button(
                    "font-clear",
                    Icon::Close,
                    t,
                    cx.listener(|s, _, _, cx| {
                        s.font.query.clear();
                        cx.notify();
                    }),
                ))
            });

        let scope = cluster(t)
            .child(segment(
                "font-scope-filtered",
                slot.scope_label(),
                !self.font.all_fonts,
                t,
                cx.listener(|s, _, _, cx| s.set_font_scope(false, cx)),
            ))
            .child(segment(
                "font-scope-all",
                "全部字体",
                self.font.all_fonts,
                t,
                cx.listener(|s, _, _, cx| s.set_font_scope(true, cx)),
            ));

        let header = row()
            .gap(px(6.))
            .child(search_box)
            .child(scope)
            .child(icon_button(
                "font-refresh",
                Icon::Reload,
                t,
                cx.listener(|s, _, _, cx| s.refresh_font_lists(cx)),
            ));

        let mut items_col = col().gap(px(2.));
        if query.is_empty() {
            let is_sys = current.is_none();
            items_col = items_col.child(
                hot("font-system", t)
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(rad(8.))
                    .when(is_sys, |s| s.bg(rgb(t.tint)))
                    .when(!is_sys, |s| s.hover(move |s| s.bg(rgb(t.hover))))
                    .child(
                        text("跟随系统", 12., if is_sys { t.on_tint } else { t.ink })
                            .flex_1()
                            .min_w_0(),
                    )
                    .when(is_sys, |r| {
                        r.child(text("已选", 11., t.on_tint).flex_none())
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.set_font_choice(slot, None, cx))),
            );
        }

        if self.font.loading && list.is_none() {
            items_col = items_col.child(text("正在读取系统字体…", 11.5, t.muted).px(px(10.)).py(px(6.)));
        } else if list.is_none_or(|fonts| fonts.is_empty()) {
            let hint = if self.font.all_fonts {
                "未获取到可用字体，请刷新列表"
            } else {
                "未获取到可用字体，请刷新或切换到「全部字体」"
            };
            items_col = items_col.child(text(hint, 11.5, t.muted).px(px(10.)).py(px(6.)));
        } else if filtered.is_empty() {
            items_col = items_col.child(text("没有匹配的字体", 11.5, t.muted).px(px(10.)).py(px(6.)));
        } else {
            for (i, item) in filtered.into_iter().enumerate() {
                let selected = current == Some(item.family.as_str());
                let chosen = item.family.clone();
                items_col = items_col.child(
                    hot(format!("font-item-{i}"), t)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(rad(8.))
                        .when(selected, |s| s.bg(rgb(t.tint)))
                        .when(!selected, |s| s.hover(move |s| s.bg(rgb(t.hover))))
                        .child(
                            text(
                                item.display_label(),
                                12.,
                                if selected { t.on_tint } else { t.ink },
                            )
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                        )
                        .when(selected, |r| {
                            r.child(text("已选", 11., t.on_tint).flex_none())
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.set_font_choice(slot, Some(chosen.clone()), cx);
                        })),
                );
            }
        }

        col()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .bg(rgb(t.paper))
            .border_t_1()
            .border_color(rgb(t.line))
            .child(header)
            .child(
                div()
                    .id("font-scroll")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .child(items_col),
            )
    }

    pub(super) fn font_section(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let mut body = group(t)
            .child(self.font_row(FontSlot::En, p.draft.font.en.as_deref(), t, cx))
            .when(self.font.picker == Some(FontSlot::En), |g| {
                g.child(self.font_picker_panel(FontSlot::En, p.draft.font.en.as_deref(), t, cx))
            })
            .child(divider(t))
            .child(self.font_row(FontSlot::Zh, p.draft.font.zh.as_deref(), t, cx))
            .when(self.font.picker == Some(FontSlot::Zh), |g| {
                g.child(self.font_picker_panel(FontSlot::Zh, p.draft.font.zh.as_deref(), t, cx))
            })
            .child(divider(t))
            .child(list_row().child(label("字体预览", t)).child(text(
                "中文示例 · Babry 0123",
                12.5,
                t.muted,
            )));

        if std::env::var_os("BABRY_FONT").is_some() {
            body = col().gap(px(6.)).child(body).child(text(
                "截图编辑器正在使用 BABRY_FONT 指定的字体",
                11.5,
                t.warn,
            ));
        }

        section("字体", body, t)
    }
}
