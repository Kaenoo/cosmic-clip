//! Popup GTK4 + wlr-layer-shell : construite une seule fois, puis simplement affichée/masquée.

use crate::{
    clipboard,
    config::{self, Config},
    preview,
    storage::{now_ms, Entry, Kind, Storage},
};
use gtk4 as gtk;
use gtk::{gdk, glib, pango, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

const CSS: &str = r#"
window.cc-window { background: transparent; }
.cc-panel {
  background-color: @theme_bg_color;
  color: @theme_fg_color;
  border-radius: 16px;
  border: 1px solid alpha(@theme_fg_color, 0.14);
  padding: 10px;
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.35);
}
.cc-list { background: transparent; }
.cc-list row { border-radius: 10px; margin: 1px 0; padding: 0; background: transparent; }
.cc-list row:hover { background-color: alpha(@theme_fg_color, 0.07); }
.cc-list row:selected { background-color: alpha(@theme_selected_bg_color, 0.35); color: @theme_fg_color; }
.cc-list row.cc-pinned { box-shadow: inset 3px 0 0 @theme_selected_bg_color; }
.cc-meta { font-size: 0.8em; opacity: 0.6; }
.cc-domain { font-weight: 600; }
.cc-link-icon { color: alpha(@theme_fg_color, 0.85); font-weight: bold; font-size: 1.3em; }
.cc-empty { opacity: 0.6; }
.cc-thumb { border-radius: 6px; }
"#;

struct Item {
    entry: Entry,
    /// texte en minuscules (borné) pour la recherche instantanée
    lower: String,
}

pub struct Ui {
    win: gtk::Window,
    backdrop: gtk::Box,
    entry: gtk::SearchEntry,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    empty: gtk::Label,
    count: gtk::Label,
    storage: Storage,
    cfg: Config,
    items: RefCell<Vec<Item>>,
    textures: RefCell<HashMap<String, gdk::Texture>>,
    dirty: Cell<bool>,
    built_at: Cell<Option<Instant>>,
}

impl Ui {
    pub fn new(cfg: Config, storage: Storage) -> Rc<Ui> {
        let provider = gtk::CssProvider::new();
        provider.load_from_data(CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }

        // --- fenêtre layer-shell plein écran transparente (sert aussi de "clic extérieur")
        let win = gtk::Window::builder().title("cosmic-clip").decorated(false).build();
        win.add_css_class("cc-window");
        win.init_layer_shell();
        win.set_layer(Layer::Overlay);
        win.set_namespace("cosmic-clip");
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            win.set_anchor(edge, true);
        }
        win.set_exclusive_zone(-1);
        win.set_keyboard_mode(KeyboardMode::Exclusive);

        let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
        backdrop.set_hexpand(true);
        backdrop.set_vexpand(true);

        // --- panneau ancré en bas à droite de l'écran actif
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
        panel.add_css_class("cc-panel");
        panel.set_size_request(cfg.width, cfg.height);
        panel.set_halign(gtk::Align::End);
        panel.set_valign(gtk::Align::End);
        panel.set_hexpand(true);
        panel.set_vexpand(true);
        panel.set_margin_end(cfg.margin_right);
        panel.set_margin_bottom(cfg.margin_bottom);

        let entry = gtk::SearchEntry::builder().placeholder_text("Rechercher… (image, url, couleur, code)").build();
        entry.set_key_capture_widget(Some(&win));

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .activate_on_single_click(true)
            .build();
        list.add_css_class("cc-list");
        list.set_focusable(false);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();

        let empty = gtk::Label::builder().label("Historique vide").vexpand(true).valign(gtk::Align::Center).build();
        empty.add_css_class("cc-empty");

        let clear = gtk::Button::with_label("Tout effacer (sauf épinglés)");
        clear.add_css_class("flat");
        clear.set_focusable(false);
        let count = gtk::Label::new(None);
        count.add_css_class("cc-meta");
        count.set_hexpand(true);
        count.set_xalign(1.0);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.append(&clear);
        footer.append(&count);

        panel.append(&entry);
        panel.append(&scroller);
        panel.append(&empty);
        panel.append(&footer);
        backdrop.append(&panel);
        win.set_child(Some(&backdrop));

        let ui = Rc::new(Ui {
            win,
            backdrop,
            entry,
            list,
            scroller,
            empty,
            count,
            storage,
            cfg,
            items: RefCell::new(Vec::new()),
            textures: RefCell::new(HashMap::new()),
            dirty: Cell::new(true),
            built_at: Cell::new(None),
        });
        ui.connect_signals(&clear);
        ui
    }

    // ------------------------------------------------------------ signaux

    fn connect_signals(self: &Rc<Self>, clear: &gtk::Button) {
        // Clic en dehors du panneau (sur le fond transparent) : fermer.
        let click = gtk::GestureClick::new();
        {
            let ui = self.clone();
            click.connect_pressed(move |_, _, x, y| {
                let target = ui.backdrop.pick(x, y, gtk::PickFlags::DEFAULT);
                if target.map_or(true, |w| w == *ui.backdrop.upcast_ref::<gtk::Widget>()) {
                    ui.hide();
                }
            });
        }
        self.backdrop.add_controller(click);

        // Clavier (phase capture : prioritaire sur le champ de recherche).
        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let ui = self.clone();
            key.connect_key_pressed(move |_, keyval, _, state| {
                let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
                match keyval {
                    gdk::Key::Escape => {
                        ui.hide();
                        glib::Propagation::Stop
                    }
                    gdk::Key::Down => {
                        ui.move_selection(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Up => {
                        ui.move_selection(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        if let Some(row) = ui.list.selected_row() {
                            ui.choose(row.index() as usize);
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Delete | gdk::Key::KP_Delete => {
                        // Suppr efface l'élément, sauf si le curseur est au milieu du texte saisi
                        let at_end = ui.entry.position() as usize >= ui.entry.text().chars().count();
                        if at_end && ui.entry.selection_bounds().is_none() {
                            ui.delete_selected();
                            glib::Propagation::Stop
                        } else {
                            glib::Propagation::Proceed
                        }
                    }
                    gdk::Key::p | gdk::Key::P if ctrl => {
                        ui.pin_selected();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
        }
        self.win.add_controller(key);

        {
            let ui = self.clone();
            self.entry.connect_changed(move |_| ui.apply_filter());
        }
        {
            let ui = self.clone();
            self.list.connect_row_activated(move |_, row| ui.choose(row.index() as usize));
        }
        {
            let ui = self.clone();
            clear.connect_clicked(move |_| {
                let _ = ui.storage.clear_unpinned();
                ui.textures.borrow_mut().clear();
                ui.refresh(None);
            });
        }
    }

    // ------------------------------------------------ affichage / masquage

    pub fn toggle(self: &Rc<Self>) {
        if self.win.is_visible() {
            self.hide();
        } else {
            self.show();
        }
    }

    pub fn show(self: &Rc<Self>) {
        self.apply_theme();
        let stale = self.built_at.get().map_or(true, |t| t.elapsed() > Duration::from_secs(20));
        if self.dirty.get() || stale {
            self.refresh(None);
        }
        self.entry.set_text("");
        self.apply_filter();
        self.win.set_visible(true);
        self.win.present();
        self.entry.grab_focus();
        let ui = self.clone();
        glib::idle_add_local_once(move || {
            if let Some(r) = ui.list.selected_row() {
                ui.ensure_visible(&r);
            }
        });
    }

    pub fn hide(&self) {
        self.win.set_visible(false);
    }

    /// Nouvelle capture : rafraîchit tout de suite si visible, sinon au prochain affichage.
    pub fn on_changed(self: &Rc<Self>) {
        if self.win.is_visible() {
            self.refresh(None);
        } else {
            self.dirty.set(true);
        }
    }

    fn apply_theme(&self) {
        let dark = match self.cfg.theme.as_str() {
            "dark" => Some(true),
            "light" => Some(false),
            _ => cosmic_is_dark(),
        };
        if let (Some(d), Some(settings)) = (dark, gtk::Settings::default()) {
            settings.set_gtk_application_prefer_dark_theme(d);
        }
    }

    // ---------------------------------------------------------- données

    /// Reconstruit la liste depuis SQLite. `prefer` = index à resélectionner (après suppression).
    fn refresh(self: &Rc<Self>, prefer: Option<usize>) {
        let entries = self.storage.list().unwrap_or_default();
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let now = now_ms();
        let mut items = Vec::with_capacity(entries.len());
        for e in entries {
            let row = self.build_row(&e, now);
            self.list.append(&row);
            let lower: String = e.content.chars().take(20_000).collect::<String>().to_lowercase();
            items.push(Item { entry: e, lower });
        }
        *self.items.borrow_mut() = items;
        self.dirty.set(false);
        self.built_at.set(Some(Instant::now()));
        self.apply_filter();

        if let Some(i) = prefer {
            let n = self.items.borrow().len() as i32;
            let mut idx = (i as i32).min(n - 1);
            while idx >= 0 {
                if let Some(r) = self.list.row_at_index(idx) {
                    if r.is_visible() {
                        self.list.select_row(Some(&r));
                        self.ensure_visible(&r);
                        break;
                    }
                }
                idx -= 1;
            }
        }
    }

    fn apply_filter(&self) {
        let q = self.entry.text().to_string();
        let items = self.items.borrow();
        let mut first: Option<gtk::ListBoxRow> = None;
        let mut shown = 0;
        for (i, item) in items.iter().enumerate() {
            if let Some(row) = self.list.row_at_index(i as i32) {
                let m = matches(item, &q);
                row.set_visible(m);
                if m {
                    shown += 1;
                    if first.is_none() {
                        first = Some(row);
                    }
                }
            }
        }
        match first {
            Some(r) => {
                self.list.select_row(Some(&r));
                self.ensure_visible(&r);
            }
            None => self.list.unselect_all(),
        }
        self.scroller.set_visible(shown > 0);
        self.empty.set_visible(shown == 0);
        self.empty.set_label(if items.is_empty() { "Historique vide" } else { "Aucun résultat" });
        self.count.set_label(&format!("{shown} élément{}", if shown > 1 { "s" } else { "" }));
    }

    // ------------------------------------------------------------ actions

    fn choose(self: &Rc<Self>, idx: usize) {
        let entry = match self.items.borrow().get(idx) {
            Some(i) => i.entry.clone(),
            None => return,
        };
        self.hide();
        let paste = self.cfg.autopaste.then(|| self.cfg.paste_command.clone());
        clipboard::copy_and_paste(entry, paste);
    }

    fn delete_selected(self: &Rc<Self>) {
        if let Some(row) = self.list.selected_row() {
            self.delete_at(row.index() as usize);
        }
    }

    fn delete_at(self: &Rc<Self>, idx: usize) {
        let removed = self.items.borrow().get(idx).map(|i| (i.entry.id, i.entry.hash.clone()));
        if let Some((id, hash)) = removed {
            let _ = self.storage.delete(id);
            self.textures.borrow_mut().remove(&hash);
            self.refresh(Some(idx));
        }
    }

    fn pin_selected(self: &Rc<Self>) {
        let Some(row) = self.list.selected_row() else { return };
        let idx = row.index() as usize;
        let id = self.items.borrow().get(idx).map(|i| i.entry.id);
        if let Some(id) = id {
            let _ = self.storage.toggle_pin(id);
            self.refresh(Some(0));
        }
    }

    fn move_selection(&self, dir: i32) {
        let n = self.items.borrow().len() as i32;
        let mut i = self.list.selected_row().map_or(if dir > 0 { -1 } else { n }, |r| r.index()) + dir;
        while i >= 0 && i < n {
            if let Some(r) = self.list.row_at_index(i) {
                if r.is_visible() {
                    self.list.select_row(Some(&r));
                    self.ensure_visible(&r);
                    return;
                }
            }
            i += dir;
        }
    }

    fn ensure_visible(&self, row: &gtk::ListBoxRow) {
        let adj = self.scroller.vadjustment();
        let a = row.allocation();
        let (top, bottom) = (a.y() as f64, (a.y() + a.height()) as f64);
        if top < adj.value() {
            adj.set_value(top);
        } else if bottom > adj.value() + adj.page_size() {
            adj.set_value(bottom - adj.page_size());
        }
    }

    // ----------------------------------------------------------- lignes

    fn thumb(&self, e: &Entry) -> Option<gdk::Texture> {
        if let Some(t) = self.textures.borrow().get(&e.hash) {
            return Some(t.clone());
        }
        let t = gdk::Texture::from_filename(e.thumb_path()).ok()?;
        self.textures.borrow_mut().insert(e.hash.clone(), t.clone());
        Some(t)
    }

    fn build_row(self: &Rc<Self>, e: &Entry, now: i64) -> gtk::ListBoxRow {
        let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        hbox.set_margin_top(7);
        hbox.set_margin_bottom(7);
        hbox.set_margin_start(10);
        hbox.set_margin_end(6);

        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_hexpand(true);
        text.set_valign(gtk::Align::Center);
        let when = preview::relative_time(now, e.created_ms);

        match e.kind {
            Kind::Color => {
                if let Some((r, g, b, a)) = preview::parse_color(&e.content) {
                    hbox.append(&swatch(r, g, b, a));
                }
                text.append(&label(e.content.trim(), &["monospace"], 1));
                text.append(&meta(&when));
            }
            Kind::Url => {
                let icon = gtk::Label::new(Some("↗"));
                icon.add_css_class("cc-link-icon");
                icon.set_valign(gtk::Align::Center);
                hbox.append(&icon);
                let domain = preview::url_domain(&e.content).unwrap_or_default();
                text.append(&label(&domain, &["cc-domain"], 1));
                text.append(&label(e.content.trim(), &["cc-meta"], 1));
                text.append(&meta(&when));
            }
            Kind::Image => {
                if let Some(tex) = self.thumb(e) {
                    let pic = gtk::Picture::for_paintable(&tex);
                    pic.set_content_fit(gtk::ContentFit::Contain);
                    pic.set_can_shrink(true);
                    pic.set_size_request(112, 64);
                    pic.set_halign(gtk::Align::Start);
                    pic.add_css_class("cc-thumb");
                    hbox.append(&pic);
                }
                text.append(&label(
                    &format!("{}×{} • {}", e.img_w, e.img_h, preview::human_size(e.img_bytes)),
                    &[],
                    1,
                ));
                text.append(&meta(&when));
            }
            Kind::Text | Kind::Code => {
                let classes: &[&str] = if e.kind == Kind::Code { &["monospace"] } else { &[] };
                text.append(&label(&preview::snippet(&e.content, 3, 160), classes, 3));
                let (lines, chars) = preview::text_stats(&e.content);
                let info = if lines > 3 || chars > 200 {
                    format!("{when} • {lines} ligne{} • {} car.", if lines > 1 { "s" } else { "" }, preview::thousands(chars))
                } else {
                    when
                };
                text.append(&meta(&info));
            }
        }
        hbox.append(&text);

        // boutons épingler / supprimer
        let pin = glyph_button(
            if e.pinned { "★" } else { "☆" },
            if e.pinned { "Désépingler (Ctrl+P)" } else { "Épingler (Ctrl+P)" },
        );
        let del = glyph_button("✕", "Supprimer (Suppr)");
        let id = e.id;
        {
            let ui = self.clone();
            pin.connect_clicked(move |_| {
                let ui = ui.clone();
                glib::idle_add_local_once(move || {
                    let _ = ui.storage.toggle_pin(id);
                    ui.refresh(None);
                });
            });
        }
        {
            let ui = self.clone();
            del.connect_clicked(move |_| {
                let ui = ui.clone();
                glib::idle_add_local_once(move || {
                    let idx = ui.items.borrow().iter().position(|i| i.entry.id == id);
                    if let Some(idx) = idx {
                        ui.delete_at(idx);
                    }
                });
            });
        }
        hbox.append(&pin);
        hbox.append(&del);

        let row = gtk::ListBoxRow::new();
        row.set_focusable(false);
        row.set_child(Some(&hbox));
        if e.pinned {
            row.add_css_class("cc-pinned");
        }
        row
    }
}

// ------------------------------------------------------------- helpers

fn matches(item: &Item, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let e = &item.entry;
    match q.as_str() {
        "image" | "images" | "img" => return e.kind == Kind::Image,
        "url" | "urls" | "lien" | "liens" | "link" => return e.kind == Kind::Url,
        "couleur" | "couleurs" | "color" | "colors" => return e.kind == Kind::Color,
        "code" => return e.kind == Kind::Code,
        "pin" | "épinglé" | "épinglés" | "epingle" => return e.pinned,
        _ => {}
    }
    e.kind != Kind::Image && item.lower.contains(&q)
}

fn label(text: &str, classes: &[&str], lines: i32) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .ellipsize(pango::EllipsizeMode::End)
        .lines(lines)
        .max_width_chars(48)
        .build();
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn meta(text: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).build();
    l.add_css_class("cc-meta");
    l
}

/// Bouton à glyphe Unicode (aucune dépendance au thème d'icônes).
fn glyph_button(glyph: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::with_label(glyph);
    b.add_css_class("flat");
    b.add_css_class("circular");
    b.set_valign(gtk::Align::Center);
    b.set_focusable(false);
    b.set_tooltip_text(Some(tip));
    b
}

fn swatch(r: f64, g: f64, b: f64, a: f64) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(24);
    area.set_content_height(24);
    area.set_valign(gtk::Align::Center);
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h, rad) = (w as f64, h as f64, 7.0);
        let pi = std::f64::consts::PI;
        cr.new_sub_path();
        cr.arc(w - rad, rad, rad, -pi / 2.0, 0.0);
        cr.arc(w - rad, h - rad, rad, 0.0, pi / 2.0);
        cr.arc(rad, h - rad, rad, pi / 2.0, pi);
        cr.arc(rad, rad, rad, pi, 3.0 * pi / 2.0);
        cr.close_path();
        cr.set_source_rgba(r, g, b, a);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(0.5, 0.5, 0.5, 0.6);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });
    area
}

/// COSMIC stocke le mode sombre dans ~/.config/cosmic/com.system76.CosmicTheme.Mode/v1/is_dark
fn cosmic_is_dark() -> Option<bool> {
    let p = config::config_home().join("cosmic/com.system76.CosmicTheme.Mode/v1/is_dark");
    match std::fs::read_to_string(p).ok()?.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}
