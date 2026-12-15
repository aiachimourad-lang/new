/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::{HashMap, HashSet};
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
))]
use std::fs;
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
))]
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{
    Button, Color32, CornerRadius, FontDefinitions, Id, Key, Label, LayerId, Modifiers, Order,
    PaintCallback, Panel, Stroke, Vec2, WidgetInfo, WidgetType,
};
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
))]
use egui::{FontData, FontFamily};
use egui_glow::{CallbackFn, EguiGlow};
use egui_winit::EventResponse;
use euclid::{Length, Point2D, Rect, Scale, Size2D};
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
))]
use log::info;
use log::warn;
use servo::{
    DeviceIndependentPixel, DevicePixel, EmbedderControlId, Image, LoadStatus,
    OffscreenRenderingContext, PixelFormat, RenderingContext, TooltipControl, WebView, WebViewId,
};
use url::Url;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::Window;

use crate::desktop::event_loop::AppEvent;
use crate::desktop::headed_window::{self, TOOLTIP_DELAY};
use crate::desktop::webview_widget::WebViewWidget;
use crate::running_app_state::{RunningAppState, UserInterfaceCommand};
use crate::window::{ServoShellWindow, TopLevelWebViewCreationRequest};

pub struct ActiveTooltip {
    id: EmbedderControlId,
    webview_id: WebViewId,
    text: String,
    shown_at: Instant,
}

/// The user interface of a headed servoshell. Currently this is implemented via
/// egui.
pub struct Gui {
    rendering_context: Rc<OffscreenRenderingContext>,
    context: EguiGlow,
    toolbar_height: Length<f32, DeviceIndependentPixel>,

    location: String,

    /// Whether the location has been edited by the user without clicking Go.
    location_dirty: bool,

    /// The [`LoadStatus`] of the active `WebView`.
    load_status: LoadStatus,

    /// The text to display in the status bar on the bottom of the window.
    status_text: Option<String>,

    pub tooltip: Option<ActiveTooltip>,

    /// Whether or not the current `WebView` can navigate backward.
    can_go_back: bool,

    /// Whether or not the current `WebView` can navigate forward.
    can_go_forward: bool,

    /// Handle to the GPU texture of the favicon.
    ///
    /// These need to be cached across egui draw calls.
    favicon_textures: HashMap<WebViewId, (egui::TextureHandle, egui::load::SizedTexture)>,

    /// A record of accessibility tree ids that correspond to extant WebViews and have already been
    /// sent to AccessKit. This is used to avoid focusing a grafted tree before it has been sent.
    /// Pruned at the end of each GUI update.
    sent_webview_accesskit_trees: HashSet<accesskit::TreeId>,

    /// AccessKit tree updates pending to be sent during the next call to [`Self::update`].
    /// This allows us to ensure that graft nodes are sent before the subtrees they graft.
    pending_accesskit_updates: Vec<accesskit::TreeUpdate>,

    /// Whether the [`WebViewWidget`] corresponding to the currently active [`WebView`] has keyboard
    /// focus within the egui interface. This remains `true` even if the application loses system
    /// focus, so that application focus can be re-set to the [`WebViewWidget`] once the application
    /// regains system focus.
    webview_widget_focused: bool,

    /// Nawa: the user's favorites (title, url), shown in the favorites bar and the menu.
    bookmarks: Vec<(String, String)>,
}

fn truncate_with_ellipsis(input: &str, max_length: usize) -> String {
    if input.chars().count() > max_length {
        let truncated: String = input.chars().take(max_length.saturating_sub(1)).collect();
        format!("{}…", truncated)
    } else {
        input.to_string()
    }
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
))]
fn load_cjk_fonts(font_candidates: &[(&str, &str)]) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut loaded_font_names = Vec::new();

    for (path_str, font_name) in font_candidates.iter() {
        let font_path = Path::new(path_str);
        if font_path.exists() {
            match fs::read(font_path) {
                Ok(bytes) => {
                    if !fonts.font_data.contains_key(*font_name) {
                        fonts
                            .font_data
                            .insert(font_name.to_string(), Arc::new(FontData::from_owned(bytes)));
                        loaded_font_names.push(font_name.to_string());
                        info!("Loaded font: {}", font_name);
                    }
                },
                Err(error) => {
                    info!("Failed to read font {}: {}", font_name, error);
                },
            }
        }
    }

    if !loaded_font_names.is_empty()
        && let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional)
    {
        proportional.append(&mut loaded_font_names);
    }

    fonts
}

#[cfg(target_os = "windows")]
fn configure_fonts() -> FontDefinitions {
    let mut fonts = load_cjk_fonts(&[
        (r"C:\Windows\Fonts\tahoma.ttf", "Tahoma"), // Arabic presentation forms
        (r"C:\Windows\Fonts\malgun.ttf", "Malgun Gothic"), // Korean
        (r"C:\Windows\Fonts\msyh.ttc", "Microsoft YaHei"), // Chinese + Japanese
    ]);
    // Nawa: Segoe UI as the primary UI font, like Microsoft Edge.
    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("Segoe UI".to_owned(), Arc::new(FontData::from_owned(bytes)));
        if let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional) {
            proportional.insert(0, "Segoe UI".to_owned());
        }
    }
    fonts
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn configure_fonts() -> FontDefinitions {
    load_cjk_fonts(&[
        (
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "Noto Sans CJK",
        ), // Ubuntu/Debian
        (
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "Noto Sans CJK",
        ), // Fedora/Arch
        // FreeBSD splits the Noto CJK fonts into regional subsets
        (
            "/usr/local/share/fonts/noto/NotoSansCJKhk-Regular.otf",
            "Noto Sans CJK HK",
        ),
        (
            "/usr/local/share/fonts/noto/NotoSansCJKjp-Regular.otf",
            "Noto Sans CJK JP",
        ),
        (
            "/usr/local/share/fonts/noto/NotoSansCJKkr-Regular.otf",
            "Noto Sans CJK KR",
        ),
        (
            "/usr/local/share/fonts/noto/NotoSansCJKsc-Regular.otf",
            "Noto Sans CJK SC",
        ),
        (
            "/usr/local/share/fonts/noto/NotoSansCJKtc-Regular.otf",
            "Noto Sans CJK TC",
        ),
        (
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "WenQuanYi Micro Hei",
        ), // common fallback
        (
            "/usr/local/share/fonts/wqy/wqy-microhei.ttc",
            "WenQuanYi Micro Hei",
        ), // FreeBSD
    ])
}

#[cfg(target_os = "macos")]
fn configure_fonts() -> FontDefinitions {
    load_cjk_fonts(&[
        (
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "Apple SD Gothic Neo",
        ), // Korean
        ("/System/Library/Fonts/STHeiti Medium.ttc", "STHeiti Medium"), // Chinese + Japanese
    ])
}

impl Drop for Gui {
    fn drop(&mut self) {
        self.rendering_context
            .make_current()
            .expect("Could not make window RenderingContext current");
        self.context.destroy();
    }
}

impl Gui {
    pub(crate) fn new(
        winit_window: &Window,
        event_loop: &ActiveEventLoop,
        event_loop_proxy: EventLoopProxy<AppEvent>,
        rendering_context: Rc<OffscreenRenderingContext>,
        initial_url: Url,
        device_pixel_override: Option<f32>,
    ) -> Self {
        rendering_context
            .make_current()
            .expect("Could not make window RenderingContext current");
        let mut context = EguiGlow::new(
            event_loop,
            rendering_context.glow_gl_api(),
            None,
            None,
            false,
        );

        let font_definitions = configure_fonts();
        context.egui_ctx.set_fonts(font_definitions);
        apply_nawa_theme(&context.egui_ctx);

        context
            .egui_winit
            .init_accesskit(event_loop, winit_window, event_loop_proxy);
        winit_window.set_visible(true);

        context.egui_ctx.options_mut(|options| {
            // Disable the builtin egui handlers for the Ctrl+Plus, Ctrl+Minus and Ctrl+0
            // shortcuts as they don't work well with servoshell's `device-pixel-ratio` CLI argument.
            options.zoom_with_keyboard = false;

            // On platforms where winit fails to obtain a system theme, fall back to a light theme
            // since it is the more common default.
            options.fallback_theme = egui::Theme::Light;

            options.zoom_factor = device_pixel_override.map_or(1.0, |device_pixel_override| {
                device_pixel_override / winit_window.scale_factor() as f32
            });
        });

        Self {
            rendering_context,
            context,
            toolbar_height: Default::default(),
            location: initial_url.to_string(),
            location_dirty: false,
            load_status: LoadStatus::Complete,
            status_text: None,
            tooltip: None,
            can_go_back: false,
            can_go_forward: false,
            favicon_textures: Default::default(),
            sent_webview_accesskit_trees: Default::default(),
            pending_accesskit_updates: vec![],
            webview_widget_focused: false,
            bookmarks: load_bookmarks(),
        }
    }

    /// See [`webview_widget_focused`](#structfield.webview_widget_focused)
    pub(crate) fn webview_widget_focused(&self) -> bool {
        self.webview_widget_focused
    }

    /// See [`webview_widget_focused`](#structfield.webview_widget_focused)
    pub(crate) fn set_webview_widget_focused(&mut self, focused: bool) {
        self.webview_widget_focused = focused;
    }

    pub(crate) fn on_window_event(
        &mut self,
        winit_window: &Window,
        event: &WindowEvent,
    ) -> EventResponse {
        self.context.on_window_event(winit_window, event)
    }

    /// The height of the top toolbar of this user inteface ie the distance from the top of the
    /// window to the position of the `WebView`.
    pub(crate) fn toolbar_height(&self) -> Length<f32, DeviceIndependentPixel> {
        self.toolbar_height
    }

    /// Return true iff the given position is over the egui toolbar.
    pub(crate) fn is_in_egui_toolbar_rect(
        &self,
        position: Point2D<f32, DeviceIndependentPixel>,
    ) -> bool {
        position.y < self.toolbar_height.get()
    }

    /// Create a frameless button with square sizing, as used in the toolbar.
    fn toolbar_button(text: &str) -> egui::Button<'_> {
        egui::Button::new(egui::RichText::new(text).size(17.0))
            .frame(false)
            .min_size(Vec2 { x: 32.0, y: 30.0 })
    }

    /// Draws a browser tab, checking for clicks and queues appropriate [`UserInterfaceCommand`]s.
    /// Using a custom widget here would've been nice, but it doesn't seem as though egui
    /// supports that, so we arrange multiple Widgets in a way that they look connected.
    fn browser_tab(
        ui: &mut egui::Ui,
        window: &ServoShellWindow,
        webview: WebView,
        favicon_texture: Option<egui::load::SizedTexture>,
        active_bg_color: Color32,
        inactive_bg_color: Color32,
    ) {
        let label = match (webview.page_title(), webview.url()) {
            (Some(title), _) if !title.is_empty() => title,
            (_, Some(url)) => url.to_string(),
            _ => "تبويب جديد".into(),
        };
        let active = window.active_webview().map(|webview| webview.id()) == Some(webview.id());

        // Setup a tab frame that will contain the favicon, title and close button
        let mut tab_frame = egui::Frame::NONE
            .corner_radius(CornerRadius {
                nw: 8,
                ne: 8,
                sw: 0,
                se: 0,
            })
            .inner_margin(egui::Margin::symmetric(4, 3))
            .begin(ui);
        {
            tab_frame.content_ui.add_space(5.0);

            let visuals = tab_frame.content_ui.visuals_mut();
            // Remove the stroke so we don't see the border between the close button and the label
            visuals.widgets.active.bg_stroke.width = 0.0;
            visuals.widgets.hovered.bg_stroke.width = 0.0;
            // Now we make sure the fill color is always the same, irrespective of state, that way
            // we can make sure that both the label and close button have the same background color
            visuals.widgets.noninteractive.weak_bg_fill = inactive_bg_color;
            visuals.widgets.inactive.weak_bg_fill = inactive_bg_color;
            visuals.widgets.hovered.weak_bg_fill = active_bg_color;
            visuals.widgets.active.weak_bg_fill = active_bg_color;
            visuals.selection.bg_fill = active_bg_color;
            visuals.selection.stroke.color = visuals.widgets.active.fg_stroke.color;
            visuals.widgets.hovered.fg_stroke.color = visuals.widgets.active.fg_stroke.color;

            // Expansion would also show that they are 2 separate widgets
            visuals.widgets.active.expansion = 0.0;
            visuals.widgets.hovered.expansion = 0.0;

            let loading = matches!(
                webview.load_status(),
                LoadStatus::Started | LoadStatus::HeadParsed
            );
            if loading {
                tab_frame.content_ui.add(egui::Spinner::new().size(14.0));
            } else if let Some(favicon) = favicon_texture {
                tab_frame.content_ui.add(
                    egui::Image::from_texture(favicon)
                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                        .bg_fill(egui::Color32::TRANSPARENT),
                );
            }

            let tab = tab_frame
                .content_ui
                // No frame: its interact rect is taller than the tab, so only the tab frame is filled.
                .add(
                    Button::selectable(active, shape_text(&truncate_with_ellipsis(&label, 24)))
                        .frame(false)
                        .min_size(Vec2 { x: 170.0, y: 26.0 }),
                )
                .on_hover_ui(|ui| {
                    ui.label(shape_text(&label));
                });

            let close_button = tab_frame
                .content_ui
                .add(egui::Button::new("×").fill(egui::Color32::TRANSPARENT));
            close_button.widget_info(|| {
                let mut info = WidgetInfo::new(WidgetType::Button);
                info.label = Some("Close".into());
                info
            });
            if close_button.clicked() || close_button.middle_clicked() || tab.middle_clicked() {
                window
                    .queue_user_interface_command(UserInterfaceCommand::CloseWebView(webview.id()));
            } else if !active && tab.clicked() {
                window.activate_webview(webview.id());
            }
        }

        let response = tab_frame.allocate_space(ui);
        let fill_color = if active || response.hovered() {
            active_bg_color
        } else {
            inactive_bg_color
        };
        tab_frame.frame.fill = fill_color;
        tab_frame.end(ui);
    }

    /// Update the user interface, but do not paint the updated state.
    pub(crate) fn update(
        &mut self,
        state: &RunningAppState,
        window: &ServoShellWindow,
        headed_window: &headed_window::HeadedWindow,
    ) {
        self.rendering_context
            .make_current()
            .expect("Could not make RenderingContext current");
        let Self {
            rendering_context,
            context,
            toolbar_height,
            location,
            location_dirty,
            favicon_textures,
            bookmarks,
            ..
        } = self;
        let homepage = state.servoshell_preferences.homepage.clone();
        let (active_title, active_url) = window
            .active_webview()
            .map(|webview| {
                (
                    webview.page_title().unwrap_or_default(),
                    webview.url().map(|url| url.to_string()).unwrap_or_default(),
                )
            })
            .unwrap_or_default();

        let winit_window = headed_window.winit_window();
        context.run(winit_window, |ctx| {
            load_pending_favicons(ctx, window, favicon_textures);

            // TODO: While in fullscreen add some way to mitigate the increased phishing risk
            // when not displaying the URL bar: https://github.com/servo/servo/issues/32443
            // Show toolbar unless fullscreen is from document (web API)
            if !headed_window.is_fullscreen_from_document() {
                // Nawa: Edge-style chrome. A tab strip on top, the active tab merging into a
                // white toolbar with a rounded address bar, then an optional favorites bar.
                let dark = ctx.style().visuals.dark_mode;
                let strip_fill = if dark {
                    Color32::from_rgb(0x1F, 0x1F, 0x1F)
                } else {
                    Color32::from_rgb(0xE8, 0xEA, 0xED)
                };
                let bar_fill = if dark {
                    Color32::from_rgb(0x2B, 0x2B, 0x2B)
                } else {
                    Color32::WHITE
                };

                // ---------------------------------------------------------------- tab strip
                let tabs_frame =
                    egui::Frame::default()
                        .fill(strip_fill)
                        .inner_margin(egui::Margin {
                            left: 8,
                            right: 8,
                            top: 6,
                            bottom: 0,
                        });
                Panel::top("tabs").frame(tabs_frame).show_inside(ctx, |ui| {
                    egui::ScrollArea::horizontal()
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                ui.available_size(),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    for (id, webview) in window.webviews().into_iter() {
                                        let favicon = favicon_textures
                                            .get(&id)
                                            .map(|(_, favicon)| favicon)
                                            .copied();
                                        Self::browser_tab(
                                            ui, window, webview, favicon, bar_fill, strip_fill,
                                        );
                                    }

                                    let new_tab_button = ui
                                        .add(Gui::toolbar_button("+"))
                                        .on_hover_text(shape_text("تبويب جديد (Ctrl+T)"));
                                    new_tab_button.widget_info(|| {
                                        let mut info = WidgetInfo::new(WidgetType::Button);
                                        info.label = Some("New tab".into());
                                        info
                                    });
                                    if new_tab_button.clicked() {
                                        window.queue_user_interface_command(
                                            UserInterfaceCommand::NewWebView,
                                        );
                                    }
                                },
                            );
                        })
                });

                // ---------------------------------------------------------------- toolbar
                let frame = egui::Frame::default()
                    .fill(bar_fill)
                    .inner_margin(egui::Margin::symmetric(8, 6));
                let toolbar = Panel::top("toolbar").frame(frame).show_inside(ctx, |ui| {
                    ui.allocate_ui_with_layout(
                        ui.available_size(),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let back_button = ui
                                .add_enabled(self.can_go_back, Gui::toolbar_button("⏴"))
                                .on_hover_text(shape_text("رجوع"));
                            back_button.widget_info(|| {
                                let mut info = WidgetInfo::new(WidgetType::Button);
                                info.label = Some("Back".into());
                                info
                            });
                            if back_button.clicked() {
                                *location_dirty = false;
                                window.queue_user_interface_command(UserInterfaceCommand::Back);
                            }

                            let forward_button = ui
                                .add_enabled(self.can_go_forward, Gui::toolbar_button("⏵"))
                                .on_hover_text(shape_text("تقدم"));
                            forward_button.widget_info(|| {
                                let mut info = WidgetInfo::new(WidgetType::Button);
                                info.label = Some("Forward".into());
                                info
                            });
                            if forward_button.clicked() {
                                *location_dirty = false;
                                window.queue_user_interface_command(UserInterfaceCommand::Forward);
                            }

                            match self.load_status {
                                LoadStatus::Started | LoadStatus::HeadParsed => {
                                    ui.add_sized(Vec2 { x: 32.0, y: 30.0 }, egui::Spinner::new());
                                },
                                LoadStatus::Complete | LoadStatus::Stopped => {
                                    let reload_button = ui
                                        .add(Gui::toolbar_button("↻"))
                                        .on_hover_text(shape_text("تحديث (F5)"));
                                    reload_button.widget_info(|| {
                                        let mut info = WidgetInfo::new(WidgetType::Button);
                                        info.label = Some("Reload".into());
                                        info
                                    });
                                    if reload_button.clicked() {
                                        *location_dirty = false;
                                        window.queue_user_interface_command(
                                            UserInterfaceCommand::Reload,
                                        );
                                    }
                                },
                            }

                            let home_button = ui
                                .add(Gui::toolbar_button("🏠"))
                                .on_hover_text(shape_text("الصفحة الرئيسية"));
                            home_button.widget_info(|| {
                                let mut info = WidgetInfo::new(WidgetType::Button);
                                info.label = Some("Home".into());
                                info
                            });
                            if home_button.clicked() {
                                *location_dirty = false;
                                window.queue_user_interface_command(UserInterfaceCommand::Go(
                                    homepage.clone(),
                                ));
                            }
                            ui.add_space(4.0);

                            ui.allocate_ui_with_layout(
                                ui.available_size(),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // Edge-style "Settings and more" menu.
                                    ui.menu_button(egui::RichText::new("☰").size(17.0), |ui| {
                                        ui.set_min_width(230.0);
                                        if ui.button(shape_text("تبويب جديد")).clicked() {
                                            window.queue_user_interface_command(
                                                UserInterfaceCommand::NewWebView,
                                            );
                                        }
                                        if ui.button(shape_text("نافذة جديدة")).clicked()
                                        {
                                            let url = Url::parse("servo:newtab")
                                                .expect("'servo:newtab' should be valid");
                                            window.queue_user_interface_command(
                                                UserInterfaceCommand::NewWindow(
                                                    TopLevelWebViewCreationRequest::WithUrl(url),
                                                ),
                                            );
                                        }
                                        ui.separator();
                                        ui.label(shape_text("المفضلة"));
                                        if bookmarks.is_empty() {
                                            ui.weak(shape_text("لا توجد مفضلة بعد، اضغط ☆"));
                                        }
                                        for (title, url) in bookmarks.iter() {
                                            if ui
                                                .button(shape_text(&truncate_with_ellipsis(
                                                    title, 34,
                                                )))
                                                .clicked()
                                            {
                                                window.queue_user_interface_command(
                                                    UserInterfaceCommand::Go(url.clone()),
                                                );
                                            }
                                        }
                                        ui.separator();
                                        let mut experimental_preferences_enabled =
                                            state.experimental_preferences_enabled();
                                        if ui
                                            .checkbox(
                                                &mut experimental_preferences_enabled,
                                                shape_text("ميزات تجريبية"),
                                            )
                                            .changed()
                                        {
                                            state.set_experimental_preferences_enabled(
                                                experimental_preferences_enabled,
                                            );
                                            window.queue_user_interface_command(
                                                UserInterfaceCommand::ReloadAll,
                                            );
                                        }
                                        if ui.button(shape_text("الإعدادات")).clicked() {
                                            window.queue_user_interface_command(
                                                UserInterfaceCommand::Go(
                                                    "servo:preferences".into(),
                                                ),
                                            );
                                        }
                                    });

                                    // Favorite star, filled when the page is saved.
                                    let saved = !active_url.is_empty()
                                        && bookmarks.iter().any(|(_, url)| *url == active_url);
                                    let star = ui
                                        .add(Gui::toolbar_button(if saved { "★" } else { "☆" }))
                                        .on_hover_text(shape_text("إضافة هذه الصفحة إلى المفضلة"));
                                    if star.clicked() && !active_url.is_empty() {
                                        if saved {
                                            bookmarks.retain(|(_, url)| *url != active_url);
                                        } else {
                                            let title = if active_title.is_empty() {
                                                active_url.clone()
                                            } else {
                                                active_title.clone()
                                            };
                                            bookmarks.push((title, active_url.clone()));
                                        }
                                        save_bookmarks(bookmarks);
                                    }

                                    let location_id = egui::Id::new("location_input");
                                    let location_field = ui.add_sized(
                                        ui.available_size(),
                                        egui::TextEdit::singleline(location)
                                            .id(location_id)
                                            .margin(egui::Margin::symmetric(14, 6))
                                            .hint_text(shape_text("ابحث في الويب أو اكتب عنوانًا")),
                                    );
                                    if location_field.changed() {
                                        *location_dirty = true;
                                    }
                                    // Handle adddress bar shortcut.
                                    if ui.input(|i| {
                                        if cfg!(target_os = "macos") {
                                            i.clone().consume_key(Modifiers::COMMAND, Key::L)
                                        } else {
                                            i.clone().consume_key(Modifiers::COMMAND, Key::L)
                                                || i.clone().consume_key(Modifiers::ALT, Key::D)
                                        }
                                    }) {
                                        location_field.request_focus();
                                    }
                                    if location_field.gained_focus()
                                        && let Some(mut state) =
                                            TextEditState::load(ui.ctx(), location_id)
                                    {
                                        state.cursor.set_char_range(Some(CCursorRange::two(
                                            CCursor::new(0),
                                            CCursor::new(location.len()),
                                        )));
                                        state.store(ui.ctx(), location_id);
                                    }
                                    if location_field.lost_focus()
                                        && ui.input(|i| i.clone().key_pressed(Key::Enter))
                                    {
                                        window.queue_user_interface_command(
                                            UserInterfaceCommand::Go(location.clone()),
                                        );
                                    }
                                },
                            );
                        },
                    );
                });
                let mut chrome_bottom = toolbar.response.rect.max.y;

                // ---------------------------------------------------------------- favorites bar
                if !bookmarks.is_empty() {
                    let bar = egui::Frame::default()
                        .fill(bar_fill)
                        .inner_margin(egui::Margin {
                            left: 10,
                            right: 10,
                            top: 0,
                            bottom: 4,
                        });
                    let mut remove: Option<usize> = None;
                    let favorites = Panel::top("favorites").frame(bar).show_inside(ctx, |ui| {
                        ui.horizontal(|ui| {
                            for (index, (title, url)) in bookmarks.iter().enumerate() {
                                let response = ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(shape_text(
                                                &truncate_with_ellipsis(title, 18),
                                            ))
                                            .size(13.0),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text(url.as_str());
                                if response.clicked() {
                                    window.queue_user_interface_command(UserInterfaceCommand::Go(
                                        url.clone(),
                                    ));
                                }
                                response.context_menu(|ui| {
                                    if ui.button(shape_text("حذف من المفضلة")).clicked()
                                    {
                                        remove = Some(index);
                                    }
                                });
                            }
                        });
                    });
                    if let Some(index) = remove {
                        bookmarks.remove(index);
                        save_bookmarks(bookmarks);
                    }
                    chrome_bottom = favorites.response.rect.max.y;
                }

                *toolbar_height = Length::new(chrome_bottom);
            } else {
                *toolbar_height = Length::default();
            }

            // If the top parts of the GUI changed size, then update the size of the WebView and also
            // the size of its RenderingContext.
            let webview_rect = ctx.available_rect_before_wrap();
            headed_window.for_each_active_dialog(window, |dialog| dialog.update(ctx, webview_rect));

            // Some other widget may have claimed focus on this tick, so detect if the currently
            // focused egui widget is still a WebView.
            let focused_widget = ctx.memory(|memory| memory.focused());
            if focused_widget.is_some_and(|focused_widget| {
                !window
                    .webview_collection()
                    .values()
                    .any(|webview| egui::Id::new(webview.id()) == focused_widget)
            }) {
                self.webview_widget_focused = false;
            }

            // Create a WebViewWidget for each webview, not just the active one, so that every
            // webview gets an AccessKit graft node. This prevents any TreeUpdates from inactive
            // webviews from causing a panic in AccessKit.
            let scale_factor =
                Scale::<_, DeviceIndependentPixel, DevicePixel>::new(ctx.pixels_per_point());
            let active_webview = window.active_webview();
            for (_, webview) in window.webviews() {
                let webview_active = active_webview.as_ref() == Some(&webview);
                let webview_contains_focus = webview_active && self.webview_widget_focused;

                // AccessKit will panic if we try to focus a graft node whose grafted tree hasn't
                // been sent yet, so we need to keep track of whether a TreeUpdate containing the
                // grafted tree has been sent before focusing the WebViewWidget if accessibility is
                // active.
                let tree_id_sent = webview
                    .accesskit_tree_id()
                    .is_none_or(|tree_id| self.sent_webview_accesskit_trees.contains(&tree_id));
                let can_take_focus = webview_active && webview.focused() && tree_id_sent;
                let panel = WebViewWidget::new(
                    webview.clone(),
                    scale_factor,
                    webview_rect,
                    webview_contains_focus,
                    can_take_focus,
                );

                // If focus moves into the WebView via keyboard or assistive technology, then we need
                // to update the GUI state to reflect that.
                if ctx.add(panel).gained_focus() {
                    self.webview_widget_focused = true;
                }
            }

            let size = Size2D::new(webview_rect.width(), webview_rect.height()) * scale_factor;
            if let Some(webview) = window.active_webview()
                && size != webview.size()
            {
                // `rect` is sized to just the WebView viewport, which is required by
                // `OffscreenRenderingContext` See:
                // <https://github.com/servo/servo/issues/38369#issuecomment-3138378527>
                webview.resize(PhysicalSize::new(size.width as u32, size.height as u32))
            }

            if let Some(status_text) = &self.status_text {
                egui::Tooltip::always_open(
                    ctx.clone(),
                    LayerId::new(Order::Tooltip, Id::new("tooltip")),
                    "tooltip layer".into(),
                    webview_rect.right_bottom(),
                )
                .show(|ui| ui.add(Label::new(status_text.clone()).extend()));
            }

            if let Some(tooltip) = &self.tooltip
                && tooltip.shown_at.elapsed() >= TOOLTIP_DELAY
            {
                egui::Tooltip::always_open(
                    ctx.clone(),
                    LayerId::new(Order::Tooltip, Id::new("embedder_tooltip")),
                    "embedder tooltip layer".into(),
                    webview_rect.right_bottom(),
                )
                .at_pointer()
                .show(|ui| ui.add(Label::new(tooltip.text.clone()).extend()));
            }

            window.repaint_webviews();

            if let Some(render_to_parent) = rendering_context.render_to_parent_callback() {
                ctx.layer_painter(LayerId::background()).add(PaintCallback {
                    rect: webview_rect,
                    callback: Arc::new(CallbackFn::new(move |info, painter| {
                        let clip = info.viewport_in_pixels();
                        let rect_in_parent = Rect::new(
                            Point2D::new(clip.left_px, clip.from_bottom_px),
                            Size2D::new(clip.width_px, clip.height_px),
                        );
                        render_to_parent(painter.gl(), rect_in_parent)
                    })),
                });
            }
        });

        // If any egui widget requested a repaint, also request a repaint for our
        // containing window. This allows egui widget to animate on their own.
        if self.context.egui_ctx.has_requested_repaint() {
            window.set_needs_repaint();
        }

        let adapter = self
            .context
            .egui_winit
            .accesskit
            .as_mut()
            .expect("guaranteed by Gui::new()");
        for tree_update in self.pending_accesskit_updates.drain(..) {
            let tree_id = tree_update.tree_id;
            adapter.update_if_active(|| tree_update);
            self.sent_webview_accesskit_trees.insert(tree_id);
        }

        // Prune any AccessKit tree ids which don't correspond to extant WebViews.
        self.sent_webview_accesskit_trees.retain(|tree_id| {
            window
                .webview_collection()
                .values()
                .any(|webview| webview.accesskit_tree_id() == Some(*tree_id))
        });
    }

    /// Paint the GUI, as of the last update.
    pub(crate) fn paint(&mut self, window: &Window) {
        self.rendering_context
            .make_current()
            .expect("Could not make RenderingContext current");
        self.rendering_context
            .parent_context()
            .prepare_for_rendering();
        self.context.paint(window);
        self.rendering_context.parent_context().present();
    }

    /// Updates the location field from the given [`RunningAppState`], unless the user has started
    /// editing it without clicking Go, returning true iff it has changed (needing an egui update).
    fn update_location_in_toolbar(&mut self, window: &ServoShellWindow) -> bool {
        // User edited without clicking Go?
        if self.location_dirty {
            return false;
        }

        let current_url_string = window
            .active_webview()
            .and_then(|webview| Some(webview.url()?.to_string()));
        match current_url_string {
            Some(location) if location != self.location => {
                self.location = location;
                true
            },
            _ => false,
        }
    }

    fn update_load_status(&mut self, window: &ServoShellWindow) -> bool {
        let state_status = window
            .active_webview()
            .map(|webview| webview.load_status())
            .unwrap_or(LoadStatus::Complete);
        let old_status = std::mem::replace(&mut self.load_status, state_status);
        let status_changed = old_status != self.load_status;

        // When the load status changes, we want the new changes to the URL to start
        // being reflected in the location bar.
        if status_changed {
            self.location_dirty = false;
        }

        status_changed
    }

    fn update_status_text(&mut self, window: &ServoShellWindow) -> bool {
        let state_status = window
            .active_webview()
            .and_then(|webview| webview.status_text());
        let old_status = std::mem::replace(&mut self.status_text, state_status);
        old_status != self.status_text
    }

    pub(crate) fn show_tooltip(&mut self, webview_id: WebViewId, control: &TooltipControl) {
        self.tooltip = Some(ActiveTooltip {
            id: control.id,
            webview_id,
            text: control.text.clone(),
            shown_at: Instant::now(),
        });
    }

    /// Clears the tooltip only if it is still the one identified by `id`, so a late hide
    /// for an old tooltip doesn't remove a newer one.
    pub(crate) fn hide_tooltip(&mut self, id: EmbedderControlId) -> bool {
        if self
            .tooltip
            .as_ref()
            .is_some_and(|tooltip| tooltip.id == id)
        {
            self.tooltip = None;
            return true;
        }
        false
    }

    /// restart the delay if a tooltip is waiting to be shown. Return true if this did.
    pub(crate) fn restart_pending_tooltip_delay(&mut self) -> bool {
        match self.tooltip {
            Some(ref mut tooltip) if tooltip.shown_at.elapsed() != Duration::from_millis(0) => {
                tooltip.shown_at = Instant::now();
                true
            },
            _ => false,
        }
    }

    pub(crate) fn dismiss_tooltips_for_webview(&mut self, webview_id: WebViewId) -> bool {
        if self
            .tooltip
            .as_ref()
            .is_some_and(|tooltip| tooltip.webview_id == webview_id)
        {
            self.tooltip = None;
            return true;
        }
        false
    }

    fn update_can_go_back_and_forward(&mut self, window: &ServoShellWindow) -> bool {
        let (can_go_back, can_go_forward) = window
            .active_webview()
            .map(|webview| (webview.can_go_back(), webview.can_go_forward()))
            .unwrap_or((false, false));
        let old_can_go_back = std::mem::replace(&mut self.can_go_back, can_go_back);
        let old_can_go_forward = std::mem::replace(&mut self.can_go_forward, can_go_forward);
        old_can_go_back != self.can_go_back || old_can_go_forward != self.can_go_forward
    }

    /// Updates all fields taken from the given [`ServoShellWindow`], such as the location field.
    /// Returns true iff the egui needs an update.
    pub(crate) fn update_webview_data(&mut self, window: &ServoShellWindow) -> bool {
        // Note: We must use the "bitwise OR" (|) operator here instead of "logical OR" (||)
        //       because logical OR would short-circuit if any of the functions return true.
        //       We want to ensure that all functions are called. The "bitwise OR" operator
        //       does not short-circuit.
        self.update_load_status(window)
            | self.update_location_in_toolbar(window)
            | self.update_status_text(window)
            | self.update_can_go_back_and_forward(window)
    }

    /// Returns true if a redraw is required after handling the provided event.
    pub(crate) fn handle_accesskit_event(
        &mut self,
        event: &egui_winit::accesskit_winit::WindowEvent,
    ) -> bool {
        match event {
            egui_winit::accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.context.egui_ctx.enable_accesskit();
                true
            },
            egui_winit::accesskit_winit::WindowEvent::ActionRequested(req) => {
                self.context
                    .egui_winit
                    .on_accesskit_action_request(req.clone());
                true
            },
            egui_winit::accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.context.egui_ctx.disable_accesskit();
                false
            },
        }
    }

    pub(crate) fn set_zoom_factor(&self, factor: f32) {
        self.context.egui_ctx.set_zoom_factor(factor);
    }

    pub(crate) fn notify_accessibility_tree_update(&mut self, tree_update: accesskit::TreeUpdate) {
        self.pending_accesskit_updates.push(tree_update);
    }
}

fn embedder_image_to_egui_image(image: &Image) -> egui::ColorImage {
    let width = image.width as usize;
    let height = image.height as usize;

    match image.format {
        PixelFormat::K8 => egui::ColorImage::from_gray([width, height], image.data()),
        PixelFormat::KA8 => {
            // Convert to rgba
            let (chunks, _) = image.data().as_chunks::<2>();
            let data: Vec<u8> = chunks
                .iter()
                .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
                .collect();
            egui::ColorImage::from_rgba_unmultiplied([width, height], &data)
        },
        PixelFormat::RGB8 => egui::ColorImage::from_rgb([width, height], image.data()),
        PixelFormat::RGBA8 => {
            egui::ColorImage::from_rgba_unmultiplied([width, height], image.data())
        },
        PixelFormat::BGRA8 => {
            // Convert from BGRA to RGBA
            let (chunks, _) = image.data().as_chunks::<4>();
            let data: Vec<u8> = chunks
                .iter()
                .flat_map(|chunk| [chunk[2], chunk[1], chunk[0], chunk[3]])
                .collect();
            egui::ColorImage::from_rgba_unmultiplied([width, height], &data)
        },
    }
}

/// Uploads all favicons that have not yet been processed to the GPU.
fn load_pending_favicons(
    ctx: &egui::Context,
    window: &ServoShellWindow,
    texture_cache: &mut HashMap<WebViewId, (egui::TextureHandle, egui::load::SizedTexture)>,
) {
    for id in window.take_pending_favicon_loads() {
        let Some(webview) = window.webview_by_id(id) else {
            continue;
        };
        let Some(favicon) = webview.favicon() else {
            texture_cache.remove(&id);
            continue;
        };

        let egui_image = embedder_image_to_egui_image(&favicon);
        let handle = ctx.load_texture(format!("favicon-{id:?}"), egui_image, Default::default());
        let texture = egui::load::SizedTexture::new(
            handle.id(),
            egui::vec2(favicon.width as f32, favicon.height as f32),
        );

        // We don't need the handle anymore but we can't drop it either since that would cause
        // the texture to be freed.
        texture_cache.insert(id, (handle, texture));
    }
}

// ==================================================================================== Nawa

/// Edge-like Fluent look for the browser chrome, light and dark.
fn apply_nawa_theme(ctx: &egui::Context) {
    let accent = Color32::from_rgb(0x00, 0x78, 0xD4);
    let accent_dark = Color32::from_rgb(0x4C, 0xC2, 0xFF);

    let mut light = egui::Visuals::light();
    light.panel_fill = Color32::WHITE;
    light.window_fill = Color32::WHITE;
    light.extreme_bg_color = Color32::from_rgb(0xF1, 0xF3, 0xF4);
    light.faint_bg_color = Color32::from_rgb(0xF5, 0xF5, 0xF5);
    light.hyperlink_color = accent;
    light.selection.bg_fill = Color32::from_rgb(0xCC, 0xE4, 0xF7);
    light.selection.stroke = Stroke::new(1.0, accent);

    let mut dark = egui::Visuals::dark();
    dark.panel_fill = Color32::from_rgb(0x2B, 0x2B, 0x2B);
    dark.window_fill = Color32::from_rgb(0x2B, 0x2B, 0x2B);
    dark.extreme_bg_color = Color32::from_rgb(0x1F, 0x1F, 0x1F);
    dark.hyperlink_color = accent_dark;
    dark.selection.bg_fill = Color32::from_rgb(0x26, 0x4F, 0x78);
    dark.selection.stroke = Stroke::new(1.0, accent_dark);

    for visuals in [&mut light, &mut dark] {
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = CornerRadius::same(8);
        }
        visuals.widgets.hovered.expansion = 0.0;
        visuals.widgets.active.expansion = 0.0;
    }

    ctx.set_visuals_of(egui::Theme::Light, light);
    ctx.set_visuals_of(egui::Theme::Dark, dark);
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.interact_size.y = 28.0;
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    });
}

fn bookmarks_file() -> Option<std::path::PathBuf> {
    let mut path = crate::prefs::default_config_dir()?;
    path.push("nawa-bookmarks.tsv");
    Some(path)
}

/// Favorites are kept as one "title<TAB>url" line each.
fn load_bookmarks() -> Vec<(String, String)> {
    let Some(path) = bookmarks_file() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let (title, url) = line.split_once('\t')?;
            Some((title.to_owned(), url.to_owned()))
        })
        .collect()
}

fn save_bookmarks(bookmarks: &[(String, String)]) {
    let Some(path) = bookmarks_file() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text: String = bookmarks
        .iter()
        .map(|(title, url)| format!("{}\t{}\n", title.replace(['\t', '\n'], " "), url))
        .collect();
    if let Err(error) = std::fs::write(path, text) {
        warn!("Could not save favorites: {error}");
    }
}

/// egui draws text left to right without Arabic shaping. This joins Arabic letters into their
/// connected forms and puts right-to-left runs in visual order, so tab titles, menus and hints
/// read correctly. The web pages themselves are shaped by Servo, not by this.
fn shape_text(text: &str) -> String {
    if !text.chars().any(is_arabic_letter) {
        return text.to_owned();
    }
    visual_order(&join_arabic(text))
}

fn is_arabic_letter(c: char) -> bool {
    arabic_forms(c).is_some()
}

fn is_transparent(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06ED}')
}

/// (isolated, final, initial, medial). `initial == 0` means the letter never joins to the next.
fn arabic_forms(c: char) -> Option<(u32, u32, u32, u32)> {
    let forms = match c {
        '\u{0621}' => (0xFE80, 0xFE80, 0, 0),
        '\u{0622}' => (0xFE81, 0xFE82, 0, 0),
        '\u{0623}' => (0xFE83, 0xFE84, 0, 0),
        '\u{0624}' => (0xFE85, 0xFE86, 0, 0),
        '\u{0625}' => (0xFE87, 0xFE88, 0, 0),
        '\u{0626}' => (0xFE89, 0xFE8A, 0xFE8B, 0xFE8C),
        '\u{0627}' => (0xFE8D, 0xFE8E, 0, 0),
        '\u{0628}' => (0xFE8F, 0xFE90, 0xFE91, 0xFE92),
        '\u{0629}' => (0xFE93, 0xFE94, 0, 0),
        '\u{062A}' => (0xFE95, 0xFE96, 0xFE97, 0xFE98),
        '\u{062B}' => (0xFE99, 0xFE9A, 0xFE9B, 0xFE9C),
        '\u{062C}' => (0xFE9D, 0xFE9E, 0xFE9F, 0xFEA0),
        '\u{062D}' => (0xFEA1, 0xFEA2, 0xFEA3, 0xFEA4),
        '\u{062E}' => (0xFEA5, 0xFEA6, 0xFEA7, 0xFEA8),
        '\u{062F}' => (0xFEA9, 0xFEAA, 0, 0),
        '\u{0630}' => (0xFEAB, 0xFEAC, 0, 0),
        '\u{0631}' => (0xFEAD, 0xFEAE, 0, 0),
        '\u{0632}' => (0xFEAF, 0xFEB0, 0, 0),
        '\u{0633}' => (0xFEB1, 0xFEB2, 0xFEB3, 0xFEB4),
        '\u{0634}' => (0xFEB5, 0xFEB6, 0xFEB7, 0xFEB8),
        '\u{0635}' => (0xFEB9, 0xFEBA, 0xFEBB, 0xFEBC),
        '\u{0636}' => (0xFEBD, 0xFEBE, 0xFEBF, 0xFEC0),
        '\u{0637}' => (0xFEC1, 0xFEC2, 0xFEC3, 0xFEC4),
        '\u{0638}' => (0xFEC5, 0xFEC6, 0xFEC7, 0xFEC8),
        '\u{0639}' => (0xFEC9, 0xFECA, 0xFECB, 0xFECC),
        '\u{063A}' => (0xFECD, 0xFECE, 0xFECF, 0xFED0),
        '\u{0640}' => (0x0640, 0x0640, 0x0640, 0x0640),
        '\u{0641}' => (0xFED1, 0xFED2, 0xFED3, 0xFED4),
        '\u{0642}' => (0xFED5, 0xFED6, 0xFED7, 0xFED8),
        '\u{0643}' => (0xFED9, 0xFEDA, 0xFEDB, 0xFEDC),
        '\u{0644}' => (0xFEDD, 0xFEDE, 0xFEDF, 0xFEE0),
        '\u{0645}' => (0xFEE1, 0xFEE2, 0xFEE3, 0xFEE4),
        '\u{0646}' => (0xFEE5, 0xFEE6, 0xFEE7, 0xFEE8),
        '\u{0647}' => (0xFEE9, 0xFEEA, 0xFEEB, 0xFEEC),
        '\u{0648}' => (0xFEED, 0xFEEE, 0, 0),
        '\u{0649}' => (0xFEEF, 0xFEF0, 0, 0),
        '\u{064A}' => (0xFEF1, 0xFEF2, 0xFEF3, 0xFEF4),
        '\u{067E}' => (0xFB56, 0xFB57, 0xFB58, 0xFB59),
        '\u{0686}' => (0xFB7A, 0xFB7B, 0xFB7C, 0xFB7D),
        '\u{0698}' => (0xFB8A, 0xFB8B, 0, 0),
        '\u{06A9}' => (0xFB8E, 0xFB8F, 0xFB90, 0xFB91),
        '\u{06AF}' => (0xFB92, 0xFB93, 0xFB94, 0xFB95),
        '\u{06CC}' => (0xFBFC, 0xFBFD, 0xFBFE, 0xFBFF),
        _ => return None,
    };
    Some(forms)
}

fn joins_next(c: char) -> bool {
    arabic_forms(c).is_some_and(|(_, _, initial, _)| initial != 0)
}

fn lam_alef(alef: char) -> Option<(u32, u32)> {
    match alef {
        '\u{0622}' => Some((0xFEF5, 0xFEF6)),
        '\u{0623}' => Some((0xFEF7, 0xFEF8)),
        '\u{0625}' => Some((0xFEF9, 0xFEFA)),
        '\u{0627}' => Some((0xFEFB, 0xFEFC)),
        _ => None,
    }
}

fn join_arabic(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let previous_letter = |i: usize| {
        chars[..i]
            .iter()
            .rev()
            .find(|c| !is_transparent(**c))
            .copied()
    };
    let next_index = |i: usize| (i + 1..chars.len()).find(|&j| !is_transparent(chars[j]));
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let Some((isolated, final_, initial, medial)) = arabic_forms(c) else {
            out.push(c);
            i += 1;
            continue;
        };
        let after_joiner = previous_letter(i).is_some_and(joins_next);
        let next = next_index(i);
        let next_char = next.map(|j| chars[j]);

        if c == '\u{0644}'
            && let Some((lig_isolated, lig_final)) = next_char.and_then(lam_alef)
        {
            let code = if after_joiner {
                lig_final
            } else {
                lig_isolated
            };
            out.extend(char::from_u32(code));
            // Keep any diacritics that sat between the lam and the alef.
            for &between in &chars[i + 1..next.unwrap_or(i + 1)] {
                out.push(between);
            }
            i = next.unwrap_or(i) + 1;
            continue;
        }

        let before_letter = initial != 0 && next_char.is_some_and(is_arabic_letter);
        let code = match (after_joiner, before_letter) {
            (true, true) => medial,
            (true, false) => final_,
            (false, true) => initial,
            (false, false) => isolated,
        };
        out.extend(char::from_u32(code));
        i += 1;
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Rtl,
    Ltr,
    Neutral,
}

fn direction_of(c: char) -> Direction {
    match c {
        '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' => {
            Direction::Rtl
        },
        c if c.is_alphanumeric() => Direction::Ltr,
        _ => Direction::Neutral,
    }
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// A small subset of the Unicode bidi algorithm, enough for one line of UI text.
fn visual_order(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut dirs: Vec<Direction> = chars.iter().map(|c| direction_of(*c)).collect();
    let base = dirs
        .iter()
        .copied()
        .find(|d| *d != Direction::Neutral)
        .unwrap_or(Direction::Rtl);

    // Neutrals take the direction of their neighbours when both agree, else the base direction.
    for i in 0..dirs.len() {
        if dirs[i] != Direction::Neutral {
            continue;
        }
        let before = dirs[..i]
            .iter()
            .rev()
            .copied()
            .find(|d| *d != Direction::Neutral);
        let after = dirs[i + 1..]
            .iter()
            .copied()
            .find(|d| *d != Direction::Neutral);
        dirs[i] = match (before, after) {
            (Some(a), Some(b)) if a == b => a,
            _ => base,
        };
    }

    // Split into runs of one direction.
    let mut runs: Vec<(Direction, Vec<char>)> = Vec::new();
    for (c, d) in chars.into_iter().zip(dirs) {
        match runs.last_mut() {
            Some((run_dir, run)) if *run_dir == d => run.push(c),
            _ => runs.push((d, vec![c])),
        }
    }
    for (d, run) in runs.iter_mut() {
        if *d == Direction::Rtl {
            run.reverse();
            for c in run.iter_mut() {
                *c = mirror(*c);
            }
        }
    }
    if base == Direction::Rtl {
        runs.reverse();
    }
    runs.into_iter().flat_map(|(_, run)| run).collect()
}
