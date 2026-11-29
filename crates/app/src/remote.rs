//! Using another Homeport PC from this one: the "Remote PCs" page (paired
//! PCs, adding one found on the home network with its short code) and the
//! full-window view of the other PC while connected.

use eframe::egui::{self, Align, Color32, Key, Layout, RichText};
use homeport_proto::{InputEvent, button};
use homeport_viewer::{Remote, RemotePc, Status, Viewer};
use homeport_proto::Shortcut;
use std::sync::{Arc, Mutex};

const ACCENT: Color32 = super::ACCENT;

/// Work done in the background (connecting and pairing can take seconds).
enum Job {
    Idle,
    Searching,
    /// (id, name, is a wake helper).
    Found(Vec<(String, String, bool)>),
    Pairing,
    Connecting(String),
    Waking(String),
    /// Something finished well (plain words).
    Done(String),
    Failed(String),
}

/// What the "Add" window adds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Adding {
    Pc,
    Helper,
}

pub struct RemoteUi {
    remote: Option<Result<Arc<Remote>, String>>,
    job: Arc<Mutex<Job>>,
    /// Waiting to be shown once connecting finishes (with the PC's id).
    connected: Arc<Mutex<Option<(Viewer, String)>>>,
    viewer: Option<Viewer>,
    /// The id of the PC being viewed.
    viewing_id: Option<String>,
    adding: Option<Adding>,
    picked: Option<(String, String)>,
    code: String,
    texture: Option<egui::TextureHandle>,
    picture: [u32; 2],
    /// Modifier keys the PC has been told are down.
    mods: egui::Modifiers,
    last_pointer: Option<egui::Pos2>,
    /// The bar with Disconnect is showing.
    bar_open: bool,
    fullscreen: bool,
}

/// The decoder's pixels (R, G, B, A in memory, alpha 255, so already
/// "premultiplied") as egui's, without touching one.
fn egui_pixels(pixels: Vec<u32>) -> Vec<Color32> {
    const { assert!(size_of::<Color32>() == size_of::<u32>() && align_of::<Color32>() == align_of::<u32>()) };
    let mut pixels = std::mem::ManuallyDrop::new(pixels);
    // SAFETY: Color32 is repr(C) four bytes, aligned to 4 like u32 (checked
    // above), any bytes are a valid one, and the Vec is given up here.
    unsafe { Vec::from_raw_parts(pixels.as_mut_ptr().cast::<Color32>(), pixels.len(), pixels.capacity()) }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where this device keeps its viewer identity and PC list.
fn viewer_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| {
        std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
    });
    base.join("homeport").join("viewer")
}

impl RemoteUi {
    pub fn new() -> Self {
        Self {
            remote: None,
            job: Arc::new(Mutex::new(Job::Idle)),
            connected: Arc::new(Mutex::new(None)),
            viewer: None,
            viewing_id: None,
            adding: None,
            picked: None,
            code: String::new(),
            texture: None,
            picture: [0, 0],
            mods: egui::Modifiers::NONE,
            last_pointer: None,
            // Development aid: HOMEPORT_MENU_OPEN=1 starts with the menu open (screenshots).
            bar_open: std::env::var_os("HOMEPORT_MENU_OPEN").is_some(),
            fullscreen: false,
        }
    }

    fn remote(&mut self) -> Result<Arc<Remote>, String> {
        self.remote
            .get_or_insert_with(|| Remote::open(&viewer_dir()).map(Arc::new).map_err(|e| format!("{e:#}")))
            .clone()
    }

    /// True while another PC fills the window.
    pub fn viewing(&mut self) -> bool {
        if let Some((v, id)) = lock(&self.connected).take() {
            self.viewer = Some(v);
            self.viewing_id = Some(id);
        }
        self.viewer.is_some()
    }

    // ------------------------------------------------------------------ page --

    /// The "Remote PCs" page. `me` is this PC's own id (left out of the search).
    pub fn page(&mut self, ui: &mut egui::Ui, this_name: &str, me: Option<&str>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Remote PCs").size(24.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(super::big_button("Add a PC", ACCENT)).clicked() {
                    self.start_search(ui.ctx(), Adding::Pc);
                }
            });
        });
        ui.label("See and use another PC or handheld with Homeport, from this one.");
        ui.add_space(10.0);
        let remote = match self.remote() {
            Ok(r) => r,
            Err(e) => {
                super::card(ui, |ui| {
                    ui.label(format!("Can't use other PCs from here: {e}"));
                });
                return;
            }
        };
        let pcs = remote.pcs();
        if pcs.is_empty() {
            super::card(ui, |ui| {
                ui.label("No PCs yet. On the other PC, open Homeport and choose \"Pair a phone\"; then choose \"Add a PC\" here.");
            });
        }
        let job_text = match &*lock(&self.job) {
            Job::Connecting(name) => Some((format!("Connecting to {name}…"), super::WARN)),
            Job::Waking(name) => Some((format!("Waking {name}…"), super::WARN)),
            Job::Done(t) if self.adding.is_none() => Some((t.clone(), ACCENT)),
            Job::Failed(e) if self.adding.is_none() => Some((e.clone(), super::WARN)),
            _ => None,
        };
        if let Some((t, color)) = job_text {
            ui.label(RichText::new(t).color(color));
            ui.add_space(6.0);
        }
        let mut forget = None;
        for pc in &pcs {
            super::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&pc.name).size(18.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(super::big_button("Connect", ACCENT)).clicked() {
                            self.connect(ui.ctx(), pc, this_name);
                        }
                        if !pc.macs.is_empty() && ui.add(super::big_button("Wake", super::WARN)).clicked() {
                            self.wake(ui.ctx(), pc);
                        }
                        if ui.button("Remove").clicked() {
                            forget = Some(pc.id.clone());
                        }
                    });
                });
                if pc.macs.is_empty() {
                    ui.label(RichText::new("Connect once while it's awake, and Wake appears here for when it sleeps.").weak());
                }
            });
            ui.add_space(8.0);
        }
        if let Some(id) = forget {
            let _ = remote.forget(&id);
        }
        ui.add_space(6.0);
        let helpers = remote.helpers();
        let mut forget_helper = None;
        super::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Wake helpers").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Add a wake helper").clicked() {
                        self.start_search(ui.ctx(), Adding::Helper);
                    }
                });
            });
            ui.label(
                "At home, Wake works by itself. A wake helper (the Homeport Wake Helper app on a TV that stays on) \
                 also wakes PCs when this device is away from home.",
            );
            for h in &helpers {
                ui.horizontal(|ui| {
                    ui.label(format!("• {}", h.name));
                    if ui.small_button("Remove").clicked() {
                        forget_helper = Some(h.id.clone());
                    }
                });
            }
        });
        if let Some(id) = forget_helper {
            let _ = remote.forget_helper(&id);
        }
        ui.add_space(6.0);
        super::card(ui, |ui| {
            ui.label(RichText::new("From Game Mode").strong());
            ui.label("Once, in Desktop Mode: open the app menu, right-click Homeport and choose \"Add to Steam\". Then start Homeport from your Library in Game Mode.");
            ui.label("While connected, tap Menu at the top of the screen for shortcuts, the other PC's screens, the controller switch and Disconnect. Steam + X opens the keyboard.");
            ui.label("Your controller works as a controller on the other PC (switch it off in Menu to use it here).");
            ui.label("Other PCs can reach this one in Desktop Mode and in Game Mode.");
        });

        if let Some(kind) = self.adding {
            self.add_modal(ui.ctx(), this_name, me, kind);
        }
    }

    fn start_search(&mut self, ctx: &egui::Context, kind: Adding) {
        self.adding = Some(kind);
        self.picked = None;
        self.code.clear();
        *lock(&self.job) = Job::Searching;
        let (job, ctx) = (self.job.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = Remote::discover_all();
            *lock(&job) = Job::Found(found);
            ctx.request_repaint();
        });
    }

    fn wake(&mut self, ctx: &egui::Context, pc: &RemotePc) {
        let Ok(remote) = self.remote() else { return };
        *lock(&self.job) = Job::Waking(pc.name.clone());
        let (job, ctx, pc) = (self.job.clone(), ctx.clone(), pc.clone());
        std::thread::spawn(move || {
            *lock(&job) = match remote.wake(&pc) {
                Ok(t) => Job::Done(t),
                Err(e) => Job::Failed(format!("Couldn't wake {}: {e:#}", pc.name)),
            };
            ctx.request_repaint();
        });
    }

    /// Connects to a paired PC by id (development aid for screenshots).
    pub fn connect_id(&mut self, ctx: &egui::Context, id: &str, this_name: &str) {
        let Ok(remote) = self.remote() else { return };
        if let Some(pc) = remote.pcs().into_iter().find(|p| p.id == id) {
            self.connect(ctx, &pc, this_name);
        }
    }

    fn connect(&mut self, ctx: &egui::Context, pc: &RemotePc, this_name: &str) {
        let Ok(remote) = self.remote() else { return };
        *lock(&self.job) = Job::Connecting(pc.name.clone());
        let (job, slot, ctx, pc, name) = (self.job.clone(), self.connected.clone(), ctx.clone(), pc.clone(), this_name.to_string());
        // The picture this screen can show, in pixels.
        let max = ctx.input(|i| {
            let s = i.viewport().monitor_size.unwrap_or(egui::vec2(1920.0, 1080.0)) * i.pixels_per_point;
            (s.x as u32, s.y as u32)
        });
        std::thread::spawn(move || {
            let woke = {
                let ctx = ctx.clone();
                Arc::new(move || ctx.request_repaint()) as Arc<dyn Fn() + Send + Sync>
            };
            match remote.connect(&pc.id, &name, max, woke) {
                Ok(v) => {
                    *lock(&slot) = Some((v, pc.id.clone()));
                    *lock(&job) = Job::Idle;
                }
                Err(e) => *lock(&job) = Job::Failed(format!("Couldn't connect to {}: {e:#}", pc.name)),
            }
            ctx.request_repaint();
        });
    }

    fn add_modal(&mut self, ctx: &egui::Context, this_name: &str, me: Option<&str>, kind: Adding) {
        let helper = kind == Adding::Helper;
        let mut close = false;
        let mut pair = false;
        let mut again = false;
        let r = egui::Modal::new(egui::Id::unique("add-remote-pc")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new(if helper { "Add a wake helper" } else { "Add a PC" }).size(20.0).strong());
            match &*lock(&self.job) {
                Job::Searching => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if helper {
                            "Looking for wake helpers on your network…"
                        } else {
                            "Looking for Homeport PCs on your network…"
                        });
                    });
                }
                Job::Pairing => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Pairing…");
                    });
                }
                Job::Failed(e) => {
                    ui.label(RichText::new(e).color(super::DANGER));
                    if ui.button("Try again").clicked() {
                        again = true;
                    }
                }
                Job::Found(found) => {
                    let found: Vec<_> =
                        found.iter().filter(|f| Some(f.0.as_str()) != me && f.2 == helper).map(|f| (f.0.clone(), f.1.clone())).collect();
                    if self.picked.is_none() {
                        if found.is_empty() {
                            ui.label(if helper {
                                "No wake helper answered. On the TV, open Homeport Wake Helper and choose \"Pair a phone\" first (it can only be found while it shows a code), then search again."
                            } else {
                                "No other Homeport PC answered. Check that it's on, on the same network, and that Homeport is running there."
                            });
                            if ui.button("Search again").clicked() {
                                again = true;
                            }
                        } else {
                            ui.label(if helper { "Choose the wake helper to add:" } else { "Choose the PC to add:" });
                            for (id, name) in &found {
                                if ui.add_sized([400.0, 36.0], egui::Button::new(RichText::new(name).size(16.0))).clicked() {
                                    self.picked = Some((id.clone(), name.clone()));
                                }
                            }
                        }
                    } else if let Some((_, name)) = &self.picked {
                        ui.label(if helper {
                            format!("Type the short code {name} shows under its QR code:")
                        } else {
                            format!("On {name}, open Homeport and choose \"Pair a phone or PC\". Type the short code it shows:")
                        });
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.code)
                                .hint_text("K7Q-M2X-9PD")
                                .font(egui::TextStyle::Heading)
                                .desired_width(240.0),
                        );
                        edit.request_focus();
                        let ok = homeport_proto::short_code::normalize(&self.code).is_some();
                        if ui.add_enabled(ok, super::big_button("Pair", ACCENT)).clicked()
                            || (ok && edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                        {
                            pair = true;
                        }
                    }
                }
                Job::Idle | Job::Connecting(_) | Job::Waking(_) | Job::Done(_) => {}
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        if r.should_close() {
            close = true;
        }
        if again {
            self.start_search(ctx, kind);
        } else if pair && let (Some((id, name)), Ok(remote)) = (self.picked.clone(), self.remote()) {
            *lock(&self.job) = Job::Pairing;
            let (job, ctx, code, me_name) = (self.job.clone(), ctx.clone(), self.code.clone(), this_name.to_string());
            std::thread::spawn(move || {
                let r = if helper { remote.pair_helper(&id, &code, &me_name) } else { remote.pair(&id, &code, &me_name) };
                *lock(&job) = match r {
                    Ok(n) if helper => Job::Done(format!("{n} can now wake your PCs.")),
                    Ok(_) => Job::Idle,
                    Err(e) => Job::Failed(format!("Couldn't pair with {name}: {e:#}")),
                };
                ctx.request_repaint();
            });
        } else if close {
            self.adding = None;
            *lock(&self.job) = Job::Idle;
        }
        // Paired: back to the list.
        if matches!(*lock(&self.job), Job::Idle | Job::Done(_)) && self.adding.is_some() && self.picked.is_some() && !pair {
            self.adding = None;
        }
    }

    // ---------------------------------------------------------------- viewer --

    /// Draws the other PC and passes on input. Call only while [`Self::viewing`].
    pub fn view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let remote = self.remote().ok();
        let Some(viewer) = self.viewer.as_ref() else { return };
        // Keep the PC's network cards, for waking it later.
        if let Some(macs) = viewer.take_wake_info()
            && let (Some(r), Some(id)) = (remote, self.viewing_id.as_ref())
        {
            let _ = r.set_macs(id, macs);
        }
        if !self.fullscreen {
            // (Not while taking development screenshots.)
            if std::env::var_os("HOMEPORT_SCREENSHOT").is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            }
            self.fullscreen = true;
        }
        let status = viewer.status();
        if let Some(f) = viewer.take_frame() {
            let (arrived, decoded) = (f.arrived, f.decoded);
            self.picture = [f.width, f.height];
            let img = egui::ColorImage::new([f.width as usize, f.height as usize], egui_pixels(f.pixels));
            match self.texture.as_mut() {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("remote-pc", img, egui::TextureOptions::LINEAR)),
            }
            viewer.handed_over(arrived, decoded);
        }
        if let Some(text) = viewer.take_clipboard() {
            ctx.copy_text(text);
        }
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, Color32::BLACK);
        // The picture, as large as fits, keeping its shape.
        let pic = if self.picture[0] > 0 {
            let (w, h) = (self.picture[0] as f32, self.picture[1] as f32);
            let scale = (full.width() / w).min(full.height() / h);
            egui::Rect::from_center_size(full.center(), egui::vec2(w * scale, h * scale))
        } else {
            full
        };
        if let Some(t) = &self.texture {
            ui.painter().image(t.id(), pic, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        let mut end = false;
        let menu = MenuInfo {
            rtt: viewer.rtt_ms(),
            features: viewer.features(),
            screens: viewer.screens(),
            controllers_on: viewer.controllers_on(),
            controllers_active: viewer.controllers_active(),
        };
        match &status {
            Status::Connecting => {
                centered(ui, full, "Connecting…");
            }
            Status::Ended { reason } => {
                centered(ui, full, &format!("Disconnected: {reason}"));
                end = matches!(self.bar(ui, &menu, true), MenuAction::Leave);
            }
            Status::Live { .. } => {
                if self.texture.is_none() {
                    centered(ui, full, "Waiting for the picture…");
                }
                // A small tab at the top, always there: it opens the menu.
                let tab = egui::Rect::from_center_size(egui::pos2(full.center().x, full.top() + 16.0), egui::vec2(120.0, 32.0));
                if self.bar_open {
                    match self.bar(ui, &menu, false) {
                        MenuAction::None => {}
                        MenuAction::Leave => end = true,
                        MenuAction::Shortcut(sc) => {
                            if let Some(v) = &self.viewer {
                                v.shortcut(sc);
                            }
                            self.bar_open = false;
                        }
                        MenuAction::Screen(i) => {
                            if let Some(v) = &self.viewer {
                                v.choose_screen(i);
                            }
                            self.bar_open = false;
                        }
                        MenuAction::Controllers(on) => {
                            if let Some(v) = &self.viewer {
                                v.set_controllers(on);
                            }
                        }
                    }
                } else {
                    if self.tab(ui, tab) {
                        self.bar_open = true;
                    }
                    end = self.send_input(&ctx, pic, tab);
                }
            }
        }
        if end {
            self.viewer = None;
            self.viewing_id = None;
            self.texture = None;
            self.picture = [0, 0];
            self.mods = egui::Modifiers::NONE;
            self.fullscreen = false;
            self.bar_open = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }

    /// The menu at the top: the delay, leaving, shortcuts, screens and the
    /// controller switch (what the PC offers).
    fn bar(&mut self, ui: &mut egui::Ui, m: &MenuInfo, ended: bool) -> MenuAction {
        let mut act = MenuAction::None;
        let light = |t: &str| RichText::new(t).color(Color32::LIGHT_GRAY);
        egui::Area::new(egui::Id::unique("remote-bar"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 8.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(Color32::from_black_alpha(225))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(620.0);
                        ui.horizontal(|ui| {
                            if let Some(ms) = m.rtt {
                                ui.label(light(&format!("{ms} ms")));
                            }
                            let label = if ended { "Back" } else { "Disconnect" };
                            if ui.add(super::big_button(label, super::DANGER)).clicked() {
                                act = MenuAction::Leave;
                            }
                            if !ended && ui.add(super::big_button("Keep using", super::ACCENT)).clicked() {
                                self.bar_open = false;
                            }
                        });
                        if ended {
                            return;
                        }
                        let button = |ui: &mut egui::Ui, text: &str, on: bool| {
                            let b = egui::Button::new(RichText::new(text).size(15.0).color(Color32::WHITE))
                                .fill(if on { ACCENT } else { Color32::from_gray(60) })
                                .min_size(egui::vec2(0.0, 38.0));
                            ui.add(b).clicked()
                        };
                        if let Some(f) = &m.features
                            && !f.shortcuts.is_empty()
                        {
                            ui.add_space(8.0);
                            ui.label(light("Shortcuts"));
                            ui.horizontal_wrapped(|ui| {
                                for sc in &f.shortcuts {
                                    if button(ui, sc.label(), false) {
                                        act = MenuAction::Shortcut(*sc);
                                    }
                                }
                            });
                        }
                        if let Some((screens, current)) = &m.screens
                            && screens.len() > 1
                        {
                            ui.add_space(8.0);
                            ui.label(light("Screen"));
                            ui.horizontal_wrapped(|ui| {
                                for (i, sc) in screens.iter().enumerate() {
                                    let text = format!("{} · {}×{}", sc.name, sc.width, sc.height);
                                    if button(ui, &text, i as u32 == *current) && i as u32 != *current {
                                        act = MenuAction::Screen(i as u32);
                                    }
                                }
                            });
                        }
                        if m.features.as_ref().is_some_and(|f| f.gamepads()) {
                            ui.add_space(8.0);
                            let mut on = m.controllers_on;
                            let text = match (on, m.controllers_active) {
                                (true, 0) => "Controller goes to the PC (press any button)".to_string(),
                                (true, 1) => "Controller goes to the PC (1 in use)".to_string(),
                                (true, n) => format!("Controllers go to the PC ({n} in use)"),
                                (false, _) => "Controller goes to the PC".to_string(),
                            };
                            if ui.checkbox(&mut on, RichText::new(text).color(Color32::WHITE)).changed() {
                                act = MenuAction::Controllers(on);
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new("Ctrl+Alt+Shift+Q also disconnects").small().color(Color32::GRAY));
                    });
            });
        act
    }

    /// The tab at the top; true when it was clicked or tapped.
    fn tab(&mut self, ui: &mut egui::Ui, at: egui::Rect) -> bool {
        let mut clicked = false;
        egui::Area::new(egui::Id::unique("remote-tab")).fixed_pos(at.min).show(ui.ctx(), |ui| {
            let b = egui::Button::new(RichText::new("Menu").color(Color32::WHITE).size(14.0))
                .fill(Color32::from_black_alpha(170))
                .corner_radius(egui::CornerRadius::same(10))
                .min_size(at.size());
            clicked = ui.add(b).clicked();
        });
        clicked
    }

    /// Passes input on to the PC, except on the tab. True if the leave shortcut was pressed.
    fn send_input(&mut self, ctx: &egui::Context, pic: egui::Rect, tab: egui::Rect) -> bool {
        let Some(viewer) = self.viewer.as_ref() else { return false };
        let mut leave = false;
        let (events, mods, hover) = ctx.input(|i| (i.events.clone(), i.modifiers, i.pointer.hover_pos()));
        let to_pc = |p: egui::Pos2| {
            ((p.x - pic.left()) / pic.width()).clamp(0.0, 1.0)
        };
        let to_pc_y = |p: egui::Pos2| ((p.y - pic.top()) / pic.height()).clamp(0.0, 1.0);
        // Modifier keys, from changes in their state (egui sends no key events for them).
        for (was, now, code) in [
            (self.mods.shift, mods.shift, 42),
            (self.mods.ctrl, mods.ctrl, 29),
            (self.mods.alt, mods.alt, 56),
            (self.mods.mac_cmd, mods.mac_cmd, 125),
        ] {
            if was != now {
                viewer.input(InputEvent::Key { code, pressed: now });
            }
        }
        self.mods = mods;
        if let Some(p) = hover
            && self.last_pointer != Some(p)
            && pic.contains(p)
        {
            self.last_pointer = Some(p);
            viewer.input(InputEvent::PointerTo { x: to_pc(p), y: to_pc_y(p) });
        }
        // Text arrives also for keys pressed on a keyboard (already sent as keys);
        // on its own it comes from an on-screen keyboard (Steam's in Game Mode).
        let typed_with_keys = events.iter().any(|e| {
            matches!(e, egui::Event::Key { pressed: true, key, physical_key, .. }
                if keys::evdev(physical_key.unwrap_or(*key)).is_some())
        });
        for ev in events {
            match ev {
                egui::Event::Text(text) if !typed_with_keys && !text.is_empty() => {
                    viewer.input(InputEvent::Text { text });
                }
                egui::Event::PointerButton { pos, .. } if tab.contains(pos) => {}
                egui::Event::PointerButton { pos, button: b, pressed, .. } if pic.contains(pos) || !pressed => {
                    let code = match b {
                        egui::PointerButton::Primary => button::LEFT,
                        egui::PointerButton::Secondary => button::RIGHT,
                        egui::PointerButton::Middle => button::MIDDLE,
                        _ => continue,
                    };
                    if pressed {
                        viewer.input(InputEvent::PointerTo { x: to_pc(pos), y: to_pc_y(pos) });
                    }
                    viewer.input(InputEvent::Button { code, pressed });
                }
                egui::Event::MouseWheel { unit, delta, .. } => {
                    let k = match unit {
                        egui::MouseWheelUnit::Point => 1.0,
                        egui::MouseWheelUnit::Line => 40.0,
                        egui::MouseWheelUnit::Page => 400.0,
                    };
                    // Positive dy scrolls down on the PC; egui's positive y is up.
                    viewer.input(InputEvent::Scroll { dx: -delta.x * k, dy: -delta.y * k });
                }
                egui::Event::Key { key: Key::Q, pressed: true, modifiers, .. }
                    if modifiers.ctrl && modifiers.alt && modifiers.shift =>
                {
                    leave = true;
                }
                egui::Event::Key { key, physical_key, pressed, repeat, .. } => {
                    if repeat {
                        continue; // the PC repeats a held key itself
                    }
                    if let Some(code) = keys::evdev(physical_key.unwrap_or(key)) {
                        viewer.input(InputEvent::Key { code, pressed });
                    }
                }
                // Ctrl+C/X/V arrive as these instead of key presses (their release does come).
                egui::Event::Copy => viewer.input(InputEvent::Key { code: 46, pressed: true }),
                egui::Event::Cut => viewer.input(InputEvent::Key { code: 45, pressed: true }),
                egui::Event::Paste(text) => {
                    // This device's clipboard goes along, so the PC pastes it.
                    viewer.clipboard(text);
                    viewer.input(InputEvent::Key { code: 47, pressed: true });
                }
                _ => {}
            }
        }
        leave
    }
}

/// What the menu shows.
struct MenuInfo {
    rtt: Option<u32>,
    features: Option<homeport_viewer::Features>,
    screens: Option<(Vec<homeport_proto::ScreenInfo>, u32)>,
    controllers_on: bool,
    controllers_active: usize,
}

enum MenuAction {
    None,
    Leave,
    Shortcut(Shortcut),
    Screen(u32),
    Controllers(bool),
}

fn centered(ui: &mut egui::Ui, full: egui::Rect, text: &str) {
    ui.painter().text(full.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(22.0), Color32::WHITE);
}


mod keys {
    use eframe::egui::Key;

    /// Linux key codes (input-event-codes.h) for the keys egui knows, by position.
    pub fn evdev(k: Key) -> Option<u32> {
        use Key::*;
        Some(match k {
            Escape => 1,
            Num1 => 2,
            Num2 => 3,
            Num3 => 4,
            Num4 => 5,
            Num5 => 6,
            Num6 => 7,
            Num7 => 8,
            Num8 => 9,
            Num9 => 10,
            Num0 => 11,
            Minus => 12,
            Equals | Plus => 13,
            Backspace => 14,
            Tab => 15,
            Q => 16,
            W => 17,
            E => 18,
            R => 19,
            T => 20,
            Y => 21,
            U => 22,
            I => 23,
            O => 24,
            P => 25,
            OpenBracket => 26,
            CloseBracket => 27,
            Enter => 28,
            A => 30,
            S => 31,
            D => 32,
            F => 33,
            G => 34,
            H => 35,
            J => 36,
            K => 37,
            L => 38,
            Semicolon | Colon => 39,
            Quote => 40,
            Backtick => 41,
            Backslash | Pipe => 43,
            Z => 44,
            X => 45,
            C => 46,
            V => 47,
            B => 48,
            N => 49,
            M => 50,
            Comma => 51,
            Period => 52,
            Slash | Questionmark => 53,
            Space => 57,
            F1 => 59,
            F2 => 60,
            F3 => 61,
            F4 => 62,
            F5 => 63,
            F6 => 64,
            F7 => 65,
            F8 => 66,
            F9 => 67,
            F10 => 68,
            F11 => 87,
            F12 => 88,
            Home => 102,
            ArrowUp => 103,
            PageUp => 104,
            ArrowLeft => 105,
            ArrowRight => 106,
            End => 107,
            ArrowDown => 108,
            PageDown => 109,
            Insert => 110,
            Delete => 111,
            _ => return None,
        })
    }
}
