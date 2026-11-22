// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! The installer window: a compact GPUI window drawn with the app's colour tokens, type and
//! motion (copied here because the app is a binary crate; keep them in step with
//! `crates/app/src/theme/`), its own caption, and every change animated.
//!
//! Screens: Welcome, Options, Progress, Done (or Failed); the uninstaller has Confirm, Progress
//! and Done. The job itself is in `job.rs`; this file only shows what it reports.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, App, AppContext, Application, AssetSource, Bounds, ClickEvent,
    Context, FontWeight, Hsla, Image, ImageFormat, IntoElement, ObjectFit, ParentElement,
    PathPromptOptions, Render, Result, SharedString, Styled, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowOptions, div, img, prelude::*, px, relative, rgb, size, svg,
};

use crate::job::{self, Event, InstallOptions, Job, Scope};
use crate::win;

const UI_FONT: &str = "Atkinson Hyperlegible Next";
static FONT_REGULAR: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/AtkinsonHyperlegibleNext-Regular.ttf"
));
static FONT_BOLD: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/AtkinsonHyperlegibleNext-Bold.ttf"
));
static BANNER_NIGHT: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/brand/installer-banner.png"
));
static BANNER_DAY: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/brand/installer-banner-light.png"
));

macro_rules! icon_file {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/icons/",
            $name
        )) as &[u8]
    };
}
const ICON_MINIMIZE: &str = "icons/minimize.svg";
const ICON_CLOSE: &str = "icons/close.svg";
const ICON_CHECK: &str = "icons/ui_check.svg";

struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            ICON_MINIMIZE => Some(Cow::Borrowed(icon_file!("minimize.svg"))),
            ICON_CLOSE => Some(Cow::Borrowed(icon_file!("close.svg"))),
            ICON_CHECK => Some(Cow::Borrowed(icon_file!("ui_check.svg"))),
            _ => None,
        })
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// The colour tokens the installer uses (the app's day and night values).
#[derive(Clone, Copy)]
struct Colors {
    chrome: Hsla,
    sheet: Hsla,
    raised: Hsla,
    field: Hsla,
    hover: Hsla,
    line: Hsla,
    ink: Hsla,
    ink2: Hsla,
    ink3: Hsla,
    pin: Hsla,
    close_hover: Hsla,
    night: bool,
}

impl Colors {
    fn of(night: bool) -> Colors {
        let c = |hex: u32| Hsla::from(rgb(hex));
        if night {
            Colors {
                chrome: c(0x121A1C),
                sheet: c(0x172124),
                raised: c(0x24323A),
                field: c(0x1C272A),
                hover: c(0x243236),
                line: c(0x2D3C40),
                ink: c(0xE4ECE9),
                ink2: c(0xAEBBB7),
                ink3: c(0x8D9C98),
                pin: c(0xF25CA2),
                close_hover: c(0xC42B1C),
                night,
            }
        } else {
            Colors {
                chrome: c(0xE4EAE8),
                sheet: c(0xFAFBFA),
                raised: c(0xFFFFFF),
                field: c(0xD9E1DE),
                hover: c(0xEBF0EE),
                line: c(0xD5DDDA),
                ink: c(0x15201D),
                ink2: c(0x46534F),
                ink3: c(0x5E6B67),
                pin: c(0xB0166C),
                close_hover: c(0xC42B1C),
                night,
            }
        }
    }
}

/// Motion tokens (the app's `QUICK` and `STANDARD`).
const QUICK_MS: u64 = 90;
const STANDARD_MS: u64 = 160;

fn animation(ms: u64, reduced: bool) -> Animation {
    let ms = if reduced { QUICK_MS.min(ms) } else { ms };
    Animation::new(Duration::from_millis(ms)).with_easing(gpui::ease_out_quint())
}

fn reduced_motion() -> bool {
    std::env::var("DISK_ATLAS_REDUCED_MOTION")
        .is_ok_and(|v| !v.trim().is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

/// True while a job runs: the window will not close then.
static BUSY: AtomicBool = AtomicBool::new(false);

/// What the process was started to do.
#[derive(Clone)]
pub enum Mode {
    Install,
    Uninstall { dir: PathBuf },
}

#[derive(Clone, PartialEq)]
enum Screen {
    Welcome,
    Options,
    Working,
    Done(Option<String>),
    Failed(String),
    Confirm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hover {
    Minimize,
    Close,
    Primary,
    Secondary,
    Change,
    ForAll,
    ForMe,
    StartMenu,
    Desktop,
    Service,
    Keep,
}

pub struct Setup {
    mode: Mode,
    screen: Screen,
    /// Counts screen changes; keys the entry animation.
    epoch: usize,
    options: InstallOptions,
    keep_data: bool,
    night_override: Option<bool>,
    hover: Option<Hover>,
    previous_hover: Option<Hover>,
    exe: PathBuf,
    current_file: String,
    bar_from: f32,
    bar_to: f32,
    bar_step: usize,
}

impl Setup {
    fn new(mode: Mode, night_override: Option<bool>, options: InstallOptions) -> Setup {
        let confirm = matches!(mode, Mode::Uninstall { .. });
        Setup {
            screen: if confirm {
                Screen::Confirm
            } else {
                Screen::Welcome
            },
            mode,
            epoch: 0,
            options,
            keep_data: true,
            night_override,
            hover: None,
            previous_hover: None,
            exe: std::env::current_exe().unwrap_or_default(),
            current_file: String::new(),
            bar_from: 0.0,
            bar_to: 0.0,
            bar_step: 0,
        }
    }

    fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.screen = screen;
        self.epoch += 1;
        cx.notify();
    }

    fn set_hover(&mut self, which: Hover, over: bool, cx: &mut Context<Self>) {
        let next = if over {
            Some(which)
        } else if self.hover == Some(which) {
            None
        } else {
            self.hover
        };
        if next != self.hover {
            self.previous_hover = self.hover;
            self.hover = next;
            cx.notify();
        }
    }

    fn pick_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.options.scope != scope {
            // A folder the user chose stays; the default of the old choice follows the new one.
            if self.options.dir == win::default_dir(self.options.scope) {
                self.options.dir = win::default_dir(scope);
            }
            self.options.scope = scope;
            cx.notify();
        }
    }

    fn change_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Install Disk Atlas here".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(chosen) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| {
                    // Always a folder named Disk Atlas of its own, so uninstalling never touches
                    // the user's other files.
                    let leaf = chosen.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    this.options.dir = if leaf.eq_ignore_ascii_case("Disk Atlas") {
                        chosen
                    } else {
                        chosen.join("Disk Atlas")
                    };
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let job = match &self.mode {
            Mode::Install => Job::Install(self.options.clone()),
            Mode::Uninstall { dir } => Job::Uninstall {
                dir: dir.clone(),
                keep_data: self.keep_data,
            },
        };
        self.current_file.clear();
        self.bar_from = 0.0;
        self.bar_to = 0.0;
        self.go(Screen::Working, cx);
        BUSY.store(true, Ordering::SeqCst);
        let events: Receiver<Event> = job::start(job, self.exe.clone());
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let mut batch = Vec::new();
                while let Ok(event) = events.try_recv() {
                    batch.push(event);
                }
                let over = this
                    .update(cx, |this, cx| {
                        let mut over = false;
                        for event in batch {
                            over |= this.on_event(event, cx);
                        }
                        over
                    })
                    .unwrap_or(true);
                if over {
                    BUSY.store(false, Ordering::SeqCst);
                    break;
                }
            }
        })
        .detach();
    }

    /// Returns true when the job is over.
    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) -> bool {
        match event {
            Event::Progress { done, total, file } => {
                let fraction = if total == 0 {
                    0.0
                } else {
                    (done as f64 / total as f64).clamp(0.0, 1.0) as f32
                };
                if (fraction - self.bar_to).abs() > 0.004 {
                    self.bar_from = self.bar_to;
                    self.bar_to = fraction;
                    self.bar_step += 1;
                }
                self.current_file = file;
                cx.notify();
                false
            }
            Event::Done { note } => {
                if matches!(self.mode, Mode::Install) {
                    job::start_resident(&self.options.dir);
                }
                self.go(Screen::Done(note), cx);
                true
            }
            Event::Failed(message) => {
                self.go(Screen::Failed(message), cx);
                true
            }
        }
    }

    fn launch(&mut self, window: &mut Window) {
        win::spawn_hidden(&self.options.dir.join("disk-atlas.exe"), &[]).ok();
        window.remove_window();
    }

    // ---- pieces ----

    fn hovered(&self, which: Hover) -> bool {
        self.hover == Some(which)
    }

    /// Whether `which` changed hover state since the last frame (so its fade plays).
    fn key(&self, which: Hover) -> usize {
        let _ = self.previous_hover;
        usize::from(self.hovered(which))
    }

    fn caption_button(
        &self,
        which: Hover,
        path: &'static str,
        area: WindowControlArea,
        colors: Colors,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let over = self.hovered(which);
        let close = which == Hover::Close;
        let fill = if close {
            colors.close_hover
        } else {
            colors.hover
        };
        let ink = if close && over {
            Hsla::from(rgb(0xFFFFFF))
        } else {
            colors.ink2
        };
        let busy_close = close && BUSY.load(Ordering::SeqCst);
        div()
            .id(path)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(46.))
            .h(px(32.))
            .occlude()
            .window_control_area(area)
            .opacity(if busy_close { 0.4 } else { 1.0 })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.set_hover(which, *over, cx)))
            .child(svg().path(path).size(px(12.)).text_color(ink))
            .with_animation(
                (SharedString::from(format!("cap-{path}")), self.key(which)),
                animation(QUICK_MS, reduced),
                move |el, t| el.bg(fill.opacity(if over { t } else { 1.0 - t })),
            )
            .into_any_element()
    }

    fn caption(&self, colors: Colors, reduced: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let title = match self.mode {
            Mode::Install => "Disk Atlas Setup",
            Mode::Uninstall { .. } => "Uninstall Disk Atlas",
        };
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(32.))
            .w_full()
            .bg(colors.chrome)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .flex_1()
                    .pl(px(14.))
                    .text_size(px(12.))
                    .text_color(colors.ink2)
                    .child(title),
            )
            .child(self.caption_button(
                Hover::Minimize,
                ICON_MINIMIZE,
                WindowControlArea::Min,
                colors,
                reduced,
                cx,
            ))
            .child(self.caption_button(
                Hover::Close,
                ICON_CLOSE,
                WindowControlArea::Close,
                colors,
                reduced,
                cx,
            ))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)] // colors and motion travel with every widget
    fn button(
        &self,
        which: Hover,
        label: &'static str,
        primary: bool,
        colors: Colors,
        reduced: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let over = self.hovered(which);
        let (base, text, wash) = if primary {
            (colors.ink, colors.sheet, colors.sheet.opacity(0.16))
        } else {
            (colors.field, colors.ink, colors.hover)
        };
        div()
            .id(label)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .h(px(32.))
            .min_w(px(96.))
            .px(px(18.))
            .rounded(px(6.))
            .border_1()
            .border_color(if primary { base } else { colors.line })
            .bg(base)
            .text_size(px(13.))
            .font_weight(FontWeight::BOLD)
            .text_color(text)
            .cursor_pointer()
            .active(|style| style.opacity(0.85))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.set_hover(which, *over, cx)))
            .on_click(on_click)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .rounded(px(6.))
                    .with_animation(
                        (SharedString::from(format!("btn-{label}")), self.key(which)),
                        animation(QUICK_MS, reduced),
                        move |el, t| el.bg(wash.opacity(if over { t } else { 1.0 - t })),
                    ),
            )
            .child(label)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)] // colors and motion travel with every widget
    fn checkbox(
        &self,
        which: Hover,
        label: &'static str,
        checked: bool,
        colors: Colors,
        reduced: bool,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let over = self.hovered(which);
        div()
            .id(label)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.set_hover(which, *over, cx)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                on_click(this, cx);
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if over { colors.ink3 } else { colors.line })
                    .bg(colors.field)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .bg(colors.pin)
                            .child(svg().path(ICON_CHECK).size(px(12.)).text_color(
                                if colors.night {
                                    colors.chrome
                                } else {
                                    Hsla::from(rgb(0xFFFFFF))
                                },
                            ))
                            .with_animation(
                                (
                                    SharedString::from(format!("check-{label}")),
                                    usize::from(checked),
                                ),
                                animation(QUICK_MS, reduced),
                                move |el, t| el.opacity(if checked { t } else { 1.0 - t }),
                            ),
                    ),
            )
            .child(div().text_size(px(13.)).text_color(colors.ink).child(label))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)] // colors and motion travel with every widget
    fn scope_card(
        &self,
        which: Hover,
        scope: Scope,
        title: &'static str,
        text: &'static str,
        colors: Colors,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let selected = self.options.scope == scope;
        let over = self.hovered(which);
        div()
            .id(title)
            .relative()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(colors.line)
            .bg(if over { colors.hover } else { colors.raised })
            .cursor_pointer()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.set_hover(which, *over, cx)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_scope(scope, cx)))
            .child(
                div()
                    .absolute()
                    .top(px(-1.))
                    .left(px(-1.))
                    .right(px(-1.))
                    .bottom(px(-1.))
                    .rounded(px(10.))
                    .border_2()
                    .border_color(colors.pin)
                    .with_animation(
                        (
                            SharedString::from(format!("card-{title}")),
                            usize::from(selected),
                        ),
                        animation(STANDARD_MS, reduced),
                        move |el, t| el.opacity(if selected { t } else { 1.0 - t }),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.ink)
                    .child(title),
            )
            .child(div().text_size(px(12.)).text_color(colors.ink2).child(text))
            .into_any_element()
    }

    fn banner(&self, colors: Colors) -> impl IntoElement {
        let bytes = if colors.night {
            BANNER_NIGHT
        } else {
            BANNER_DAY
        };
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()));
        // The pictures are not exactly the 4:1 of the 560 x 140 slot; `Cover` trims the margin
        // instead of leaving bars.
        img(image)
            .object_fit(ObjectFit::Cover)
            .w_full()
            .h(px(140.))
            .flex_none()
    }

    fn heading(text: &'static str, colors: Colors) -> gpui::Div {
        div()
            .text_size(px(20.))
            .font_weight(FontWeight::BOLD)
            .text_color(colors.ink)
            .child(text)
    }

    fn footer(&self, left: Option<gpui::AnyElement>, right: Vec<gpui::AnyElement>) -> gpui::Div {
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .pt(px(8.));
        // A spacer, not `justify_between`: the right group must sit at the right edge even when
        // the left one is empty or the screen above it wraps text.
        row = row.child(div().flex().gap(px(8.)).children(left));
        row = row.child(div().flex_1());
        row.child(div().flex().gap(px(8.)).children(right))
    }

    // ---- screens ----

    fn welcome(&self, colors: Colors, reduced: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let summary = format!(
            "Version {} · {} · {}",
            job::VERSION,
            match self.options.scope {
                Scope::All => "For everyone",
                Scope::User => "Just for me",
            },
            self.options.dir.display()
        );
        let hint = match self.options.scope {
            Scope::All => "Asks for administrator permission once.",
            Scope::User => "No administrator permission needed.",
        };
        let install = self.button(
            Hover::Primary,
            "Install",
            true,
            colors,
            reduced,
            cx.listener(|this, _: &ClickEvent, _, cx| this.start(cx)),
            cx,
        );
        let options = self.button(
            Hover::Secondary,
            "Options",
            false,
            colors,
            reduced,
            cx.listener(|this, _: &ClickEvent, _, cx| this.go(Screen::Options, cx)),
            cx,
        );
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.banner(colors))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_between()
                    .px(px(24.))
                    .pt(px(16.))
                    .pb(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.ink2)
                                    .truncate()
                                    .child(summary),
                            )
                            .child(
                                div()
                                    .h(px(18.))
                                    .text_size(px(12.))
                                    .text_color(colors.ink3)
                                    .child(hint),
                            ),
                    )
                    .child(self.footer(
                        Some(options.into_any_element()),
                        vec![install.into_any_element()],
                    )),
            )
            .into_any_element()
    }

    fn options_screen(
        &self,
        colors: Colors,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let back = self.button(
            Hover::Secondary,
            "Back",
            false,
            colors,
            reduced,
            cx.listener(|this, _: &ClickEvent, _, cx| this.go(Screen::Welcome, cx)),
            cx,
        );
        let install = self.button(
            Hover::Primary,
            "Install",
            true,
            colors,
            reduced,
            cx.listener(|this, _: &ClickEvent, _, cx| this.start(cx)),
            cx,
        );
        let change = self.button(
            Hover::Change,
            "Change…",
            false,
            colors,
            reduced,
            cx.listener(|this, _: &ClickEvent, _, cx| this.change_folder(cx)),
            cx,
        );
        // The index service (Z3) is a system service: offered for "For everyone" only.
        let service_row = (self.options.scope == Scope::All).then(|| {
            div()
                .flex()
                .flex_col()
                .child(self.checkbox(
                    Hover::Service,
                    "Disk Atlas index service",
                    self.options.service,
                    colors,
                    reduced,
                    |this, _| this.options.service = !this.options.service,
                    cx,
                ))
                .child(
                    div()
                        .pl(px(24.))
                        .text_size(px(12.))
                        .text_color(colors.ink2)
                        .child(
                            "Lets Disk Atlas list file names on NTFS drives fast. Runs in the background as a system service and serves names to people who sign in on this PC, including names they may not be able to open. Settings > Disks can stop the app using it.",
                        ),
                )
                .with_animation(
                    ("service-row", self.epoch),
                    animation(STANDARD_MS, reduced),
                    |el, t| el.opacity(t),
                )
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(12.))
            .px(px(24.))
            .pt(px(16.))
            .pb(px(20.))
            .child(Self::heading("Options", colors))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(self.scope_card(
                        Hover::ForAll,
                        Scope::All,
                        "For everyone",
                        "Program Files. Asks for administrator permission once.",
                        colors,
                        reduced,
                        cx,
                    ))
                    .child(self.scope_card(
                        Hover::ForMe,
                        Scope::User,
                        "Just for me",
                        "Your user folder. No permission prompt.",
                        colors,
                        reduced,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .px(px(10.))
                            .rounded(px(6.))
                            .bg(colors.field)
                            .text_size(px(12.))
                            .text_color(colors.ink)
                            .truncate()
                            .child(self.options.dir.display().to_string()),
                    )
                    .child(change),
            )
            .child(
                div()
                    .flex()
                    .gap(px(24.))
                    .child(self.checkbox(
                        Hover::StartMenu,
                        "Start menu shortcut",
                        self.options.start_menu,
                        colors,
                        reduced,
                        |this, _| this.options.start_menu = !this.options.start_menu,
                        cx,
                    ))
                    .child(self.checkbox(
                        Hover::Desktop,
                        "Desktop shortcut",
                        self.options.desktop,
                        colors,
                        reduced,
                        |this, _| this.options.desktop = !this.options.desktop,
                        cx,
                    )),
            )
            .children(service_row)
            .child(div().flex_1())
            .child(self.footer(
                Some(back.into_any_element()),
                vec![install.into_any_element()],
            ))
            .into_any_element()
    }

    fn working(&self, colors: Colors, reduced: bool) -> gpui::AnyElement {
        let installing = matches!(self.mode, Mode::Install);
        let (from, to) = (self.bar_from, self.bar_to);
        let percent = (to * 100.0).round() as u32;
        div()
            .flex()
            .flex_col()
            .justify_center()
            .size_full()
            .gap(px(14.))
            .px(px(32.))
            .child(Self::heading(
                if installing {
                    "Installing Disk Atlas"
                } else {
                    "Removing Disk Atlas"
                },
                colors,
            ))
            .child(
                div()
                    .h(px(18.))
                    .text_size(px(12.))
                    .text_color(colors.ink2)
                    .truncate()
                    .child(self.current_file.clone()),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(8.))
                    .rounded(px(4.))
                    .bg(colors.field)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .rounded(px(4.))
                            .bg(colors.pin)
                            .with_animation(
                                ("bar", self.bar_step),
                                animation(STANDARD_MS, reduced),
                                move |el, t| el.w(relative(from + (to - from) * t)),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.ink3)
                    .child(format!("{percent}%")),
            )
            .into_any_element()
    }

    fn finished(
        &self,
        title: &'static str,
        text: String,
        error: bool,
        colors: Colors,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let close = self.button(
            Hover::Secondary,
            "Close",
            !error && !matches!(self.mode, Mode::Install),
            colors,
            reduced,
            |_, window, _| window.remove_window(),
            cx,
        );
        let mut right = vec![close.into_any_element()];
        if !error && matches!(self.mode, Mode::Install) {
            right = vec![
                self.button(
                    Hover::Secondary,
                    "Close",
                    false,
                    colors,
                    reduced,
                    |_, window, _| window.remove_window(),
                    cx,
                )
                .into_any_element(),
                self.button(
                    Hover::Primary,
                    "Launch Disk Atlas",
                    true,
                    colors,
                    reduced,
                    cx.listener(|this, _: &ClickEvent, window, _| this.launch(window)),
                    cx,
                )
                .into_any_element(),
            ];
        } else if error && matches!(self.mode, Mode::Install) {
            right = vec![
                self.button(
                    Hover::Secondary,
                    "Close",
                    false,
                    colors,
                    reduced,
                    |_, window, _| window.remove_window(),
                    cx,
                )
                .into_any_element(),
                self.button(
                    Hover::Primary,
                    "Try again",
                    true,
                    colors,
                    reduced,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.go(Screen::Options, cx)),
                    cx,
                )
                .into_any_element(),
            ];
        }
        let mut column = div().flex().flex_col().size_full();
        if !error {
            column = column.child(self.banner(colors));
        }
        column
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_between()
                    .px(px(24.))
                    .pt(px(16.))
                    .pb(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(Self::heading(title, colors))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(if error { colors.ink } else { colors.ink2 })
                                    .child(text),
                            ),
                    )
                    .child(self.footer(None, right)),
            )
            .into_any_element()
    }

    fn confirm(&self, colors: Colors, reduced: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let dir = match &self.mode {
            Mode::Uninstall { dir } => dir.display().to_string(),
            Mode::Install => String::new(),
        };
        let cancel = self.button(
            Hover::Secondary,
            "Cancel",
            false,
            colors,
            reduced,
            |_, window, _| window.remove_window(),
            cx,
        );
        let remove = self.button(
            Hover::Primary,
            "Uninstall",
            true,
            colors,
            reduced,
            cx.listener(|this, _: &ClickEvent, _, cx| this.start(cx)),
            cx,
        );
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(12.))
            .px(px(24.))
            .pt(px(24.))
            .pb(px(20.))
            .child(Self::heading("Remove Disk Atlas?", colors))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(colors.ink2)
                    .child(format!("This removes the program from {dir}.")),
            )
            .child(self.checkbox(
                Hover::Keep,
                "Keep my settings and search cache",
                self.keep_data,
                colors,
                reduced,
                |this, _| this.keep_data = !this.keep_data,
                cx,
            ))
            .child(div().flex_1())
            .child(self.footer(
                Some(cancel.into_any_element()),
                vec![remove.into_any_element()],
            ))
            .into_any_element()
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let night = self
            .night_override
            .unwrap_or_else(|| cx.window_appearance() != gpui::WindowAppearance::Light);
        let colors = Colors::of(night);
        let reduced = reduced_motion();
        let _ = window;
        let screen = match self.screen.clone() {
            Screen::Welcome => self.welcome(colors, reduced, cx),
            Screen::Options => self.options_screen(colors, reduced, cx),
            Screen::Working => self.working(colors, reduced),
            Screen::Done(note) => {
                let (title, text) = match self.mode {
                    Mode::Install => (
                        "Disk Atlas is installed",
                        "Open it from the Start menu, or launch it now.".to_owned(),
                    ),
                    Mode::Uninstall { .. } => (
                        "Disk Atlas was removed",
                        if self.keep_data {
                            "Your settings and search cache were kept.".to_owned()
                        } else {
                            "Your settings and search cache were removed too.".to_owned()
                        },
                    ),
                };
                let text = match note {
                    Some(note) => format!("{text} {note}"),
                    None => text,
                };
                self.finished(title, text, false, colors, reduced, cx)
            }
            Screen::Failed(message) => {
                let title = match self.mode {
                    Mode::Install => "Setup could not finish",
                    Mode::Uninstall { .. } => "Uninstall could not finish",
                };
                self.finished(title, message, true, colors, reduced, cx)
            }
            Screen::Confirm => self.confirm(colors, reduced, cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(colors.sheet)
            .font_family(UI_FONT)
            .text_color(colors.ink)
            .child(self.caption(colors, reduced, cx))
            .child(
                div().relative().flex_1().overflow_hidden().child(
                    // Absolute, so the screen's size comes from the window and never from its text.
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .child(screen)
                        .with_animation(
                            ("screen", self.epoch),
                            animation(STANDARD_MS, reduced),
                            |el, t| el.opacity(t),
                        ),
                ),
            )
    }
}

/// Opens the window and runs until it closes.
pub fn run(mode: Mode, night_override: Option<bool>, options: InstallOptions) {
    Application::new()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            cx.text_system()
                .add_fonts(vec![Cow::Borrowed(FONT_REGULAR), Cow::Borrowed(FONT_BOLD)])
                .ok();
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(560.), px(460.)), cx);
            let title = match mode {
                Mode::Install => "Disk Atlas Setup",
                Mode::Uninstall { .. } => "Uninstall Disk Atlas",
            };
            let window_options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(560.), px(460.))),
                is_resizable: false,
                ..Default::default()
            };
            let opened = cx.open_window(window_options, move |window, cx| {
                window.on_window_should_close(cx, |_, _| !BUSY.load(Ordering::SeqCst));
                cx.new(|_| Setup::new(mode.clone(), night_override, options.clone()))
            });
            if opened.is_err() {
                cx.quit();
                return;
            }
            cx.activate(true);
        });
}
