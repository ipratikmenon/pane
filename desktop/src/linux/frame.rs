//! The window around the page: tabs, toolbar, address field, search in the page, notices.
//! Sizes, colours and icons are those of `src/ui.rs`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{cairo, gdk, gio, glib, pango};

use super::{with, App};
use crate::core::{Core, Kind, TabId};
use crate::keys::Cmd;
use crate::shields::site;

struct Palette {
    bg: &'static str,
    tab: &'static str,
    tabline: &'static str,
    line: &'static str,
    field: &'static str,
    hover: &'static str,
    text: &'static str,
    muted: &'static str,
    dim: &'static str,
    accent: &'static str,
    page: &'static str,
}

const DARK: Palette = Palette { bg: "#191919", tab: "#2a2a2a", tabline: "#444444", line: "#353535", field: "#252525", hover: "#2f2f2f", text: "#f0f0f0", muted: "#a1a1a1", dim: "#757575", accent: "#d97757", page: "#121212" };
const LIGHT: Palette = Palette { bg: "#fafafa", tab: "#ffffff", tabline: "#d0d0d0", line: "#e2e2e2", field: "#eeeeee", hover: "#e8e8e8", text: "#1a1a1a", muted: "#666666", dim: "#9a9a9a", accent: "#c6613f", page: "#ffffff" };

/// Group colours, soft enough to carry dark text on either theme. Also the tiles of sites without a picture.
const GROUPS: [&str; 8] = ["#d97757", "#8fb8de", "#9cc79a", "#e3c16f", "#c3a6dc", "#e39bb0", "#86c5c0", "#b5b1a6"];

pub fn css(dark: bool) -> String {
    let p = if dark { &DARK } else { &LIGHT };
    // Longer names first: `$tab` is the start of `$tabline`.
    let names = [("$tabline", p.tabline), ("$tab", p.tab), ("$bg", p.bg), ("$line", p.line), ("$field", p.field), ("$hover", p.hover), ("$text", p.text), ("$muted", p.muted), ("$dim", p.dim), ("$accent", p.accent), ("$page", p.page)];
    let mut css = names.iter().fold(include_str!("style.css").to_string(), |t, (n, c)| t.replace(n, c));
    for (i, c) in GROUPS.iter().enumerate() {
        css.push_str(&format!(".g{i} {{ background: {c}; }}\n"));
    }
    css
}

// ---- Icons ----

/// Icons on a 20-unit grid: `M`, `L` and `C` with absolute points, `Z` closes. One 1.4-unit round pen draws them all.
pub mod path {
    pub const PLUS: &str = "M10 3.5L10 16.5M3.5 10L16.5 10";
    pub const CROSS: &str = "M5 5L15 15M15 5L5 15";
    pub const BACK: &str = "M17 10L3 10M8.5 4.5L3 10L8.5 15.5";
    pub const FORWARD: &str = "M3 10L17 10M11.5 4.5L17 10L11.5 15.5";
    pub const RELOAD: &str = "M17 3L17 7.5L12.5 7.5M17 7.5C15.8 4.8 13.1 3 10 3C6.1 3 3 6.1 3 10C3 13.9 6.1 17 10 17C13.2 17 15.8 15 16.7 12.2";
    pub const ENGINE: &str = "M4 2.5L16 2.5C16.8 2.5 17.5 3.2 17.5 4L17.5 16C17.5 16.8 16.8 17.5 16 17.5L4 17.5C3.2 17.5 2.5 16.8 2.5 16L2.5 4C2.5 3.2 3.2 2.5 4 2.5ZM2.5 10L17.5 10M9 6.3L13.5 6.3M9 13.7L13.5 13.7";
    pub const GLOBE: &str = "M10 2C14.4 2 18 5.6 18 10C18 14.4 14.4 18 10 18C5.6 18 2 14.4 2 10C2 5.6 5.6 2 10 2ZM10 2C12 4.2 13 7 13 10C13 13 12 15.8 10 18C8 15.8 7 13 7 10C7 7 8 4.2 10 2ZM2 10L18 10";
    /// Three dots: lines without a length, under a wider pen.
    pub const MORE: &str = "M5 10L5 10M10 10L10 10M15 10L15 10";
    pub const DOWN: &str = "M5 7.5L10 12.5L15 7.5";
    pub const UP: &str = "M5 12.5L10 7.5L15 12.5";
    pub const RIGHT: &str = "M7.5 5L12.5 10L7.5 15";
    pub const FIND: &str = "M8.5 3C11.5 3 14 5.5 14 8.5C14 11.5 11.5 14 8.5 14C5.5 14 3 11.5 3 8.5C3 5.5 5.5 3 8.5 3ZM12.6 12.6L17 17";
    pub const VERTICAL: &str = "M4.5 3L15.5 3C16.6 3 17.5 3.9 17.5 5L17.5 15C17.5 16.1 16.6 17 15.5 17L4.5 17C3.4 17 2.5 16.1 2.5 15L2.5 5C2.5 3.9 3.4 3 4.5 3ZM8 3L8 17M4.7 6.5L5.8 6.5M4.7 9.5L5.8 9.5";
    pub const ORGANIZE: &str = "M3 4L9 4L9 9L3 9ZM3 12L9 12L9 17L3 17ZM12 5L17 5M12 8L15 8M12 13L17 13M12 16L15 16";
    pub const SPACES: &str = "M3 7L13 7L13 17L3 17ZM6 7L6 3.5L16.5 3.5L16.5 14L13 14";
    pub const PEN: &str = "M4 16L4.8 12.4L13.6 3.6L16.4 6.4L7.6 15.2ZM11.8 5.4L14.6 8.2";
    pub const BIN: &str = "M3.5 5.5L16.5 5.5M7.5 5.5L7.5 3L12.5 3L12.5 5.5M5 5.5L5.8 17L14.2 17L15 5.5M8.3 8.5L8.6 14M11.7 8.5L11.4 14";
}

fn parse(path: &str) -> Vec<(char, Vec<f64>)> {
    path.char_indices().filter(|(_, c)| c.is_ascii_uppercase()).map(|(i, c)| {
        let rest = &path[i + 1..];
        let end = rest.find(|c: char| c.is_ascii_uppercase()).unwrap_or(rest.len());
        (c, rest[..end].split_whitespace().filter_map(|n| n.parse().ok()).collect())
    }).collect()
}

/// An icon in the colour of the text around it. Its path can be changed: see [`set_icon`].
pub fn icon(path: &'static str, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::builder().content_width(size).content_height(size).halign(gtk::Align::Center).valign(gtk::Align::Center).can_target(false).accessible_role(gtk::AccessibleRole::Presentation).build();
    set_icon(&a, path);
    a
}

pub fn set_icon(a: &gtk::DrawingArea, path: &'static str) {
    a.set_draw_func(move |a, cr, w, _| {
        let c = a.color();
        let k = f64::from(w) / 20.0;
        cr.scale(k, k);
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), c.alpha().into());
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        cr.set_line_width(if path == path::MORE { 2.8 } else { 1.4 });
        for (op, n) in parse(path) {
            match op {
                'M' => cr.move_to(n[0], n[1]),
                'L' => cr.line_to(n[0], n[1]),
                'C' => cr.curve_to(n[0], n[1], n[2], n[3], n[4], n[5]),
                _ => cr.close_path(),
            }
        }
        let _ = cr.stroke();
    });
}

pub fn icon_button(path: &'static str, size: i32, tip: &str) -> (gtk::Button, gtk::DrawingArea) {
    let i = icon(path, size);
    let b = gtk::Button::builder().child(&i).css_classes(["icon"]).valign(gtk::Align::Center).focus_on_click(false).build();
    name(&b, tip);
    (b, i)
}

/// What a button is for: shown when the mouse rests on it, and read out.
pub fn name(b: &impl IsA<gtk::Widget>, tip: &str) {
    b.set_tooltip_text(Some(tip));
    b.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(tip)]);
}

pub fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).ellipsize(pango::EllipsizeMode::End).single_line_mode(true).css_classes([class]).build()
}

/// The picture of a site, or a coloured tile with its first letter.
pub fn tile(a: &App, of: &str) -> gtk::Widget {
    let hold = |w: &gtk::Widget, class: &str| {
        let b = gtk::CenterBox::builder().css_classes(["tile", class]).valign(gtk::Align::Center).halign(gtk::Align::Center).build();
        b.set_center_widget(Some(w));
        b.upcast::<gtk::Widget>()
    };
    if let Some(t) = a.icon(of) {
        let i = gtk::Image::from_paintable(Some(&t));
        i.set_pixel_size(16);
        return hold(i.upcast_ref(), "plain");
    }
    match of.chars().find(|c| c.is_alphanumeric()) {
        Some(c) => {
            let n = of.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) % GROUPS.len() as u32;
            hold(gtk::Label::new(Some(&c.to_uppercase().to_string())).upcast_ref(), &format!("g{n}"))
        }
        None => hold(icon(path::GLOBE, 16).upcast_ref(), "plain"),
    }
}

// ---- Tabs ----

/// A tab in the strip. It stays the same widget while the tab lives, so that a press on it is never lost.
struct TabItem {
    id: TabId,
    root: gtk::Overlay,
    button: gtk::Button,
    title: gtk::Label,
    picture: gtk::Stack,
    image: gtk::Image,
    mark: gtk::Box,
}

impl TabItem {
    fn new(id: TabId) -> Self {
        let image = gtk::Image::builder().pixel_size(16).build();
        let picture = gtk::Stack::builder().hhomogeneous(true).valign(gtk::Align::Center).build();
        picture.add_named(&icon(path::GLOBE, 18), Some("globe"));
        picture.add_named(&image, Some("image"));
        picture.add_named(&gtk::Spinner::builder().spinning(true).build(), Some("spin"));
        let title = label("", "words");
        title.set_hexpand(true);
        title.set_margin_end(22);
        title.set_max_width_chars(17);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        row.append(&picture);
        row.append(&title);
        let button = gtk::Button::builder().child(&row).css_classes(["tab"]).valign(gtk::Align::Center).focus_on_click(false).build();
        button.connect_clicked(move |_| with(|a| a.tell(|c| c.select_id(id))));
        let (close, _) = icon_button(path::CROSS, 14, "Close tab");
        close.add_css_class("x");
        close.set_halign(gtk::Align::End);
        close.set_margin_end(5);
        close.connect_clicked(move |_| with(|a| a.tell(|c| c.close(id))));
        let mark = gtk::Box::builder().css_classes(["mark"]).valign(gtk::Align::End).margin_start(8).margin_end(8).margin_bottom(3).can_target(false).visible(false).build();
        let root = gtk::Overlay::builder().child(&button).build();
        root.add_overlay(&close);
        root.add_overlay(&mark);
        let click = gtk::GestureClick::builder().button(0).build();
        click.connect_pressed(|g, _, _, _| {
            // Else the bar around it opens the menu of the window.
            if g.current_button() == 3 {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        click.connect_released(move |g, _, x, y| match g.current_button() {
            2 => with(|a| a.tell(|c| c.close(id))),
            3 => {
                if let Some(w) = g.widget() {
                    super::menu::tab_menu(&w, x, y, id);
                }
            }
            _ => {}
        });
        root.add_controller(click);
        TabItem { id, root, button, title, picture, image, mark }
    }

    fn show(&self, a: &App, c: &Core, i: usize) {
        let t = &c.tabs[i];
        self.title.set_label(&t.title);
        self.button.set_tooltip_text(Some(&t.title));
        self.button.update_property(&[gtk::accessible::Property::Label(&t.title)]);
        let class = |w: &gtk::Widget, n: &str, on: bool| if on { w.add_css_class(n) } else { w.remove_css_class(n) };
        class(self.button.upcast_ref(), "active", i == c.active);
        class(self.root.upcast_ref(), "on", i == c.active);
        class(self.button.upcast_ref(), "asleep", !t.live && !t.url.is_empty());
        let picture = a.icon(site(&t.url));
        self.picture.set_visible_child_name(if t.loading && t.live { "spin" } else if picture.is_some() { "image" } else { "globe" });
        self.image.set_paintable(picture.as_ref());
        self.image.set_opacity(if t.live { 1.0 } else { 0.5 });
        let color = t.group.and_then(|g| c.groups.iter().find(|x| x.id == g)).map(|g| format!("g{}", usize::from(g.color) % GROUPS.len()));
        self.mark.set_visible(color.is_some());
        self.mark.set_css_classes(&["mark", color.as_deref().unwrap_or("")]);
    }
}

// ---- The window ----

pub struct Frame {
    pub window: gtk::ApplicationWindow,
    pub style: gtk::CssProvider,
    /// The page of each tab that has one, by the number of the tab.
    pub pages: gtk::Stack,
    pub strip_menu: gtk::Button,
    pub more: gtk::Button,
    pub address: gtk::Entry,
    frame: gtk::Box,
    strip: gtk::Box,
    tabs: gtk::Box,
    across: gtk::ScrolledWindow,
    down: gtk::ScrolledWindow,
    side: gtk::Box,
    controls: gtk::WindowControls,
    side_menu: gtk::Button,
    back: gtk::Button,
    forward: gtk::Button,
    reload: gtk::Button,
    reload_icon: gtk::DrawingArea,
    engine: gtk::Button,
    find: gtk::Box,
    find_text: gtk::Entry,
    find_count: gtk::Label,
    status: gtk::Label,
    toast: gtk::Box,
    toast_text: gtk::Label,
    toast_open: gtk::Button,
    toast_dir: RefCell<Option<PathBuf>>,
    toasts: Cell<u32>,
    items: RefCell<Vec<TabItem>>,
    /// What the strip was last made of: tabs and headings of groups, in order.
    order: RefCell<Vec<(bool, u32)>>,
    /// The user is changing the address.
    pub editing: Cell<bool>,
    hints: gtk::Popover,
    hint_list: gtk::Box,
    hint_at: Cell<Option<usize>>,
    hint_urls: RefCell<Vec<String>>,
}

impl Frame {
    pub fn new(app: &gtk::Application, private: bool) -> Self {
        let style = gtk::CssProvider::new();
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &style, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        let window = gtk::ApplicationWindow::builder().application(app).title("Pane").default_width(1180).default_height(800).css_classes(["pane"]).show_menubar(false).handle_menubar_accel(false).build();
        let row = || gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let press = |b: &gtk::Button, c: Cmd| b.connect_clicked(move |_| with(|a| a.run(c)));

        // Tabs.
        let menu_tip = "Search tabs, workspaces (Ctrl+Shift+A)";
        let (strip_menu, _) = icon_button(path::DOWN, 18, menu_tip);
        let (side_menu, _) = icon_button(path::DOWN, 18, menu_tip);
        press(&strip_menu, Cmd::Tabs);
        press(&side_menu, Cmd::Tabs);
        let tabs = gtk::Box::builder().spacing(4).css_classes(["tabs"]).build();
        let across = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::External).vscrollbar_policy(gtk::PolicyType::Never).propagate_natural_width(true).build();
        let down = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
        let (plus, _) = icon_button(path::PLUS, 18, "New tab (Ctrl+T)");
        press(&plus, Cmd::NewTab);
        let strip = row();
        strip.add_css_class("strip");
        strip.append(&gtk::WindowControls::new(gtk::PackType::Start));
        strip.append(&strip_menu);
        strip.append(&across);
        strip.append(&plus);
        strip.append(&gtk::Box::builder().hexpand(true).build());
        let chip = || gtk::Label::builder().label("Private").css_classes(["private"]).valign(gtk::Align::Center).tooltip_text("Nothing from this window is kept").visible(private).build();
        strip.append(&chip());
        strip.append(&gtk::WindowControls::new(gtk::PackType::End));

        // Toolbar.
        let (back, _) = icon_button(path::BACK, 20, "Back (Alt+Left)");
        let (forward, _) = icon_button(path::FORWARD, 20, "Forward (Alt+Right)");
        let (reload, reload_icon) = icon_button(path::RELOAD, 20, "Reload (Ctrl+R)");
        press(&back, Cmd::Back);
        press(&forward, Cmd::Forward);
        press(&reload, Cmd::Reload);
        let address = gtk::Entry::builder().placeholder_text("Search or type an address").hexpand(true).valign(gtk::Align::Center).css_classes(["address"]).input_purpose(gtk::InputPurpose::Url).build();
        address.update_property(&[gtk::accessible::Property::Label("Address")]);
        let (engine, _) = icon_button(path::ENGINE, 20, "");
        press(&engine, Cmd::Full);
        let (more, _) = icon_button(path::MORE, 20, "Menu (F10)");
        press(&more, Cmd::Menu);
        let bar = row();
        bar.add_css_class("bar");
        for w in [&back, &forward, &reload] {
            bar.append(w);
        }
        bar.append(&address);
        for w in [&engine, &more] {
            bar.append(w);
        }
        let controls = gtk::WindowControls::new(gtk::PackType::End);
        bar.append(&controls);

        let frame = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["frame"]).build();
        let line = || gtk::Separator::new(gtk::Orientation::Horizontal);
        frame.append(&strip);
        let under = line();
        strip.bind_property("visible", &under, "visible").sync_create().build();
        frame.append(&under);
        frame.append(&bar);
        frame.append(&line());
        window.set_titlebar(Some(&gtk::WindowHandle::builder().child(&frame).build()));

        // Tabs down the left.
        let side = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["side"]).width_request(219).hexpand(false).build();
        let top = row();
        top.add_css_class("top");
        let inner = row();
        inner.append(&icon(path::PLUS, 18));
        inner.append(&label("New tab", "words"));
        let wide = gtk::Button::builder().child(&inner).css_classes(["wide"]).hexpand(true).focus_on_click(false).build();
        name(&wide, "New tab (Ctrl+T)");
        press(&wide, Cmd::NewTab);
        top.append(&side_menu);
        top.append(&wide);
        top.append(&chip());
        side.append(&top);
        side.append(&down);

        // The page and what floats over it.
        let pages = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        pages.add_named(&gtk::Box::builder().css_classes(["empty"]).build(), Some("empty"));
        let over = gtk::Overlay::builder().child(&pages).build();
        let status = gtk::Label::builder().css_classes(["status"]).halign(gtk::Align::Start).valign(gtk::Align::End).ellipsize(pango::EllipsizeMode::Middle).max_width_chars(80).can_target(false).visible(false).build();
        over.add_overlay(&status);

        let find = row();
        find.add_css_class("find");
        (find.set_halign(gtk::Align::End), find.set_valign(gtk::Align::Start), find.set_margin_end(22), find.set_margin_top(10), find.set_visible(false));
        let find_text = gtk::Entry::builder().placeholder_text("Find in page").width_chars(24).build();
        let find_count = label("", "muted");
        find_count.set_width_chars(10);
        let (prev, _) = icon_button(path::UP, 18, "Previous (Shift+Enter)");
        let (next, _) = icon_button(path::DOWN, 18, "Next (Enter)");
        let (shut, _) = icon_button(path::CROSS, 16, "Close (Esc)");
        find.append(&find_text);
        find.append(&find_count);
        for b in [&prev, &next, &shut] {
            find.append(b);
        }
        over.add_overlay(&find);
        prev.connect_clicked(|_| with(|a| a.find_next(true)));
        next.connect_clicked(|_| with(|a| a.find_next(false)));
        shut.connect_clicked(|_| with(|a| a.find_end()));
        find_text.connect_changed(|e| {
            let t = e.text();
            with(|a| a.find(&t));
        });
        let k = gtk::EventControllerKey::new();
        k.set_propagation_phase(gtk::PropagationPhase::Capture);
        k.connect_key_pressed(|_, k, _, m| match k {
            gdk::Key::Return | gdk::Key::KP_Enter => {
                with(|a| a.find_next(m.contains(gdk::ModifierType::SHIFT_MASK)));
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        find_text.add_controller(k);

        let toast = row();
        toast.add_css_class("toast");
        (toast.set_halign(gtk::Align::Center), toast.set_valign(gtk::Align::End), toast.set_margin_bottom(22), toast.set_visible(false));
        let toast_text = label("", "words");
        toast_text.set_max_width_chars(70);
        toast_text.set_margin_end(8);
        let toast_open = gtk::Button::builder().label("Open folder").css_classes(["text"]).build();
        toast_open.connect_clicked(|_| with(|a| {
            if let Some(d) = a.ui.toast_dir.borrow().as_ref() {
                gtk::FileLauncher::new(Some(&gio::File::for_path(d))).launch(Some(&a.ui.window), None::<&gio::Cancellable>, |_| {});
            }
            a.ui.toast.set_visible(false);
        }));
        toast.append(&toast_text);
        toast.append(&toast_open);
        over.add_overlay(&toast);

        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.append(&side);
        let edge = gtk::Separator::new(gtk::Orientation::Vertical);
        side.bind_property("visible", &edge, "visible").sync_create().build();
        body.append(&edge);
        body.append(&over);
        window.set_child(Some(&body));

        let hint_list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let hints = gtk::Popover::builder().child(&hint_list).has_arrow(false).autohide(false).can_focus(false).position(gtk::PositionType::Bottom).css_classes(["pop"]).build();
        hints.set_parent(&address);
        address.connect_destroy({ let h = hints.clone(); move |_| h.unparent() });

        Frame {
            window, style, pages, strip_menu, more, address, frame, strip, tabs, across, down, side, controls, side_menu, back, forward, reload, reload_icon, engine, find, find_text, find_count, status, toast,
            toast_text, toast_open, toast_dir: RefCell::default(), toasts: Cell::new(0), items: RefCell::default(), order: RefCell::default(), editing: Cell::new(false),
            hints, hint_list, hint_at: Cell::new(None), hint_urls: RefCell::default(),
        }
    }

    pub fn listen(&self) {
        let focus = gtk::EventControllerFocus::new();
        focus.connect_enter(|_| with(|a| {
            a.ui.editing.set(true);
            // After GTK has put its cursor where the mouse was.
            glib::idle_add_local_once(|| with(|a| a.ui.address.select_region(0, -1)));
        }));
        focus.connect_leave(|_| with(|a| {
            a.ui.editing.set(false);
            a.ui.hints.popdown();
            a.changed();
        }));
        self.address.add_controller(focus);
        self.address.connect_changed(|e| {
            let t = e.text();
            with(|a| {
                if a.ui.editing.get() {
                    a.ui.suggest(a, &t);
                }
            });
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(|_, k, _, _| {
            let mut used = true;
            with(|a| match k {
                gdk::Key::Return | gdk::Key::KP_Enter => {
                    let t = a.ui.hint_at.get().and_then(|i| a.ui.hint_urls.borrow().get(i).cloned()).unwrap_or_else(|| a.ui.address.text().into());
                    a.ui.go(a, &t);
                }
                gdk::Key::Escape => a.focus_page(),
                gdk::Key::Down | gdk::Key::Up if a.ui.hints.is_visible() => a.ui.hint_step(k == gdk::Key::Down),
                _ => used = false,
            });
            if used { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.address.add_controller(keys);
        // Long tabs give way first; when even the icons fill the row, the buttons on them go.
        self.across.hadjustment().connect_changed(|h| {
            let w = h.page_size();
            with(|a| {
                let n = a.ui.items.borrow().len().max(1) as f64;
                if w / n < 74.0 { a.ui.tabs.add_css_class("tight") } else { a.ui.tabs.remove_css_class("tight") }
            });
        });
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.connect_scroll(|_, _, dy| {
            with(|a| {
                let h = a.ui.across.hadjustment();
                h.set_value(h.value() + dy * 60.0);
            });
            glib::Propagation::Stop
        });
        self.across.add_controller(wheel);
    }

    /// Goes to what was typed or chosen.
    fn go(&self, a: &App, text: &str) {
        self.hints.popdown();
        self.editing.set(false);
        if text.trim().is_empty() {
            return;
        }
        a.tell(|c| c.typed(text));
        a.focus_page();
    }

    // ---- Suggestions below the address ----

    fn suggest(&self, a: &App, text: &str) {
        self.hint_at.set(None);
        while let Some(w) = self.hint_list.first_child() {
            self.hint_list.remove(&w);
        }
        let found: Vec<(String, String)> = a.core.borrow().store.suggest(text, 6).iter().map(|p| (p.url.clone(), p.title.clone())).collect();
        for (url, title) in &found {
            let words = gtk::Box::new(gtk::Orientation::Vertical, 0);
            words.set_hexpand(true);
            words.set_valign(gtk::Align::Center);
            words.append(&label(if title.is_empty() { url } else { title }, "words"));
            words.append(&label(url, "below"));
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.append(&tile(a, site(url)));
            row.append(&words);
            let b = gtk::Button::builder().child(&row).css_classes(["line", "page"]).can_focus(false).build();
            let u = url.clone();
            b.connect_clicked(move |_| with(|a| a.ui.go(a, &u)));
            self.hint_list.append(&b);
        }
        self.hint_urls.replace(found.into_iter().map(|f| f.0).collect());
        if self.hint_urls.borrow().is_empty() {
            self.hints.popdown();
        } else {
            self.hint_list.set_size_request((self.address.width() - 16).clamp(200, 900), -1);
            self.hints.popup();
        }
    }

    fn hint_step(&self, down: bool) {
        let n = self.hint_urls.borrow().len();
        let at = match (self.hint_at.get(), down) {
            (None, true) => Some(0),
            (None, false) => Some(n - 1),
            (Some(i), true) => (i + 1 < n).then_some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        self.hint_at.set(at);
        let mut w = self.hint_list.first_child();
        let mut i = 0;
        while let Some(x) = w {
            if at == Some(i) { x.add_css_class("at") } else { x.remove_css_class("at") }
            w = x.next_sibling();
            i += 1;
        }
    }

    // ---- Showing what is ----

    pub fn refresh(&self, a: &App) {
        let c = a.core.borrow();
        if c.tabs.is_empty() {
            return;
        }
        self.arrange(&c);
        self.show_tabs(a, &c);
        let t = c.tab();
        let has = !t.url.is_empty();
        self.back.set_sensitive(c.can_go_back());
        self.forward.set_sensitive(t.live && t.forward);
        self.reload.set_sensitive(has);
        let busy = t.loading && t.live;
        set_icon(&self.reload_icon, if busy { path::CROSS } else { path::RELOAD });
        name(&self.reload, if busy { "Stop" } else { "Reload (Ctrl+R)" });
        let reads = has && t.live && t.kind == Kind::Press;
        self.engine.set_sensitive(t.url.starts_with("http") && c.reading);
        if reads { self.engine.add_css_class("lit") } else { self.engine.remove_css_class("lit") }
        name(&self.engine, &if !has {
            "Which engine shows the page".to_string()
        } else if reads {
            "Shown by the reading engine, in little memory. Press for WebKit on this site (F8)".to_string()
        } else if !c.reading {
            "Shown by WebKit. The reading engine is off".to_string()
        } else if t.why.is_empty() {
            "Shown by WebKit. Press to try the reading engine on this site (F8)".to_string()
        } else {
            format!("Shown by WebKit: {}. Press to try the reading engine again (F8)", t.why)
        });
        if !self.editing.get() && self.address.text() != t.url {
            self.address.set_text(&t.url);
            self.address.set_position(0);
        }
        self.window.set_title(Some(&format!("{} - Pane", t.title)));
    }

    /// Tabs on top or down the left.
    fn arrange(&self, c: &Core) {
        if self.tabs.parent().is_some() && c.vertical == (self.tabs.orientation() == gtk::Orientation::Vertical) {
            return;
        }
        let (from, to) = if c.vertical { (&self.across, &self.down) } else { (&self.down, &self.across) };
        from.set_child(None::<&gtk::Widget>);
        self.tabs.set_orientation(if c.vertical { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
        // A scrolled window puts what cannot scroll itself into a holder of its own.
        to.set_child(Some(&self.tabs));
        self.strip.set_visible(!c.vertical);
        self.side.set_visible(c.vertical && !self.window.is_fullscreen());
        self.controls.set_visible(c.vertical);
        if c.vertical { self.frame.add_css_class("vertical") } else { self.frame.remove_css_class("vertical") }
    }

    fn show_tabs(&self, a: &App, c: &Core) {
        let mut order: Vec<(bool, u32)> = Vec::new();
        for t in &c.tabs {
            let g = t.group.and_then(|g| c.groups.iter().find(|x| x.id == g));
            if let Some(g) = g.filter(|g| !order.contains(&(true, g.id))) {
                order.push((true, g.id));
            }
            // The open tab is always there, also when its group is folded.
            if g.is_none_or(|g| !g.collapsed) || t.id == c.tab().id {
                order.push((false, t.id));
            }
        }
        let mut items = self.items.borrow_mut();
        let names: String = c.groups.iter().map(|g| format!("{}{}{}", g.name, g.color, g.collapsed)).collect();
        if order != *self.order.borrow() || self.tabs.widget_name() != names {
            self.tabs.set_widget_name(&names);
            while let Some(w) = self.tabs.first_child() {
                self.tabs.remove(&w);
            }
            items.retain(|i| c.tabs.iter().any(|t| t.id == i.id));
            for (group, id) in &order {
                if *group {
                    let Some(g) = c.groups.iter().find(|g| g.id == *id) else { continue };
                    let b = gtk::Button::builder().label(&g.name).css_classes(["chip".to_string(), format!("g{}", usize::from(g.color) % GROUPS.len())]).valign(gtk::Align::Center).focus_on_click(false).build();
                    name(&b, if g.collapsed { "Unfold this group" } else { "Fold this group" });
                    let id = g.id;
                    b.connect_clicked(move |_| with(|a| {
                        if let Some(g) = a.core.borrow_mut().groups.iter_mut().find(|g| g.id == id) {
                            g.collapsed = !g.collapsed;
                        }
                        a.changed();
                    }));
                    self.tabs.append(&b);
                    continue;
                }
                if !items.iter().any(|i| i.id == *id) {
                    items.push(TabItem::new(*id));
                }
                if let Some(i) = items.iter().find(|i| i.id == *id) {
                    self.tabs.append(&i.root);
                }
            }
            self.order.replace(order);
            let id = c.tab().id;
            glib::timeout_add_local_once(Duration::from_millis(60), move || with(|a| a.ui.reveal(id)));
        }
        for (i, t) in c.tabs.iter().enumerate() {
            if let Some(x) = items.iter().find(|x| x.id == t.id) {
                x.show(a, c, i);
            }
        }
    }

    /// Scrolls the strip so that this tab can be seen.
    fn reveal(&self, id: TabId) {
        let items = self.items.borrow();
        let Some(b) = items.iter().find(|i| i.id == id).and_then(|i| i.root.compute_bounds(&self.tabs)) else { return };
        self.across.hadjustment().clamp_page(b.x().into(), (b.x() + b.width()).into());
        self.down.vadjustment().clamp_page(b.y().into(), (b.y() + b.height()).into());
    }

    /// The button that the tab menu hangs from.
    pub fn tab_button(&self) -> gtk::Button {
        if self.side.is_visible() { self.side_menu.clone() } else { self.strip_menu.clone() }
    }

    // ---- Find, notices ----

    pub fn find_open(&self) {
        self.find.set_visible(true);
        self.find_text.grab_focus();
        self.find_text.select_region(0, -1);
    }

    pub fn finding(&self) -> bool {
        self.find.is_visible()
    }

    pub fn find_close(&self) {
        self.find.set_visible(false);
        self.find_count.set_label("");
    }

    pub fn found(&self, n: usize) {
        self.find_count.set_label(&match n {
            _ if self.find_text.text().is_empty() => String::new(),
            0 => "Not found".into(),
            1 => "1 place".into(),
            n => format!("{n} places"),
        });
    }

    /// Where a link leads, at the edge of the page.
    pub fn hint(&self, link: &str) {
        self.status.set_visible(!link.is_empty());
        self.status.set_label(link);
    }

    /// A word at the foot of the page, for a few seconds. `dir` adds a button that opens this folder.
    pub fn notice(&self, text: &str, dir: Option<PathBuf>) {
        self.toast_text.set_label(text);
        self.toast_open.set_visible(dir.is_some());
        self.toast_dir.replace(dir);
        self.toast.set_visible(true);
        let n = self.toasts.get() + 1;
        self.toasts.set(n);
        glib::timeout_add_local_once(Duration::from_secs(6), move || with(|a| {
            if a.ui.toasts.get() == n {
                a.ui.toast.set_visible(false);
            }
        }));
    }

    /// About the size of a page that is not placed yet.
    pub fn room(&self) -> (i32, i32) {
        let (w, h) = (self.pages.width(), self.pages.height());
        let (dw, dh) = self.window.default_size();
        if w > 1 && h > 1 { (w - 14, h) } else { (dw - 14, dh - 82) }
    }

    /// Full screen: GTK takes the title bar away by itself.
    pub fn fill(&self, on: bool) {
        self.side.set_visible(!on && self.tabs.orientation() == gtk::Orientation::Vertical);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_colours_have_a_value() {
        for dark in [false, true] {
            let c = css(dark);
            assert!(!c.replace("`$name`", "").contains('$'), "a name is left");
        }
    }

    #[test]
    fn icons_can_be_drawn() {
        for p in [path::PLUS, path::CROSS, path::BACK, path::FORWARD, path::RELOAD, path::ENGINE, path::GLOBE, path::MORE, path::DOWN, path::UP, path::RIGHT, path::FIND, path::VERTICAL, path::ORGANIZE, path::SPACES, path::PEN, path::BIN] {
            for (op, n) in parse(p) {
                assert_eq!(n.len(), match op { 'M' | 'L' => 2, 'C' => 6, _ => 0 }, "{p}");
            }
        }
    }
}