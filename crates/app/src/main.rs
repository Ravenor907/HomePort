//! The Homeport window on the PC: status, pairing, phones, settings.
//! It talks to the background program (`homeport run`) over a private socket.

use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Margin, RichText, Stroke, Vec2};
use homeport_control::{self as ctl, Reply, Request, Status};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod remote;

const ACCENT: Color32 = Color32::from_rgb(47, 111, 237);
const GOOD: Color32 = Color32::from_rgb(34, 160, 90);
const WARN: Color32 = Color32::from_rgb(214, 140, 20);
const DANGER: Color32 = Color32::from_rgb(200, 60, 60);
const SERVICE: &str = "app-homeport-app.homeport@autostart.service";

fn main() -> eframe::Result {
    let start_pairing = std::env::args().any(|a| a == "--pair");
    // As a Flatpak there is no service to start Homeport; opening the window starts it.
    if homeport_control::flatpak_id().is_some() && homeport_control::call(&Request::Status).is_err() {
        start_background();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Homeport")
            .with_app_id(homeport_control::app_id())
            .with_inner_size([880.0, 640.0])
            .with_min_inner_size([680.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Homeport",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, start_pairing)))),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Phones,
    Remote,
    Settings,
    Activity,
    Help,
}

/// What the background poller last saw.
#[derive(Default)]
struct Shared {
    status: Option<Status>,
    error: Option<String>,
    /// Result of the last action: text, success, when.
    toast: Option<(String, bool, f64)>,
    busy: bool,
}

struct Pairing {
    code: String,
    /// The same offer as a short code, for another PC or handheld.
    short: String,
    qr: Option<qrcode::QrCode>,
    /// `last_paired` when the offer opened, to spot a new pairing.
    paired_before: Option<(String, u64)>,
    done: Option<String>,
}

struct App {
    shared: Arc<Mutex<Shared>>,
    page: Page,
    pairing: Option<Pairing>,
    want_pairing: bool,
    /// Settings being edited (saved with "Save").
    draft: Option<ctl::SettingsView>,
    rename: Option<(String, String)>,
    confirm_forget: Option<(String, String)>,
    start_at_login: Option<bool>,
    /// Development aid: HOMEPORT_SCREENSHOT=file.ppm saves the window and quits.
    shot: Option<(String, u32)>,
    remote: remote::RemoteUi,
    /// The background program is another version than this window: what to say.
    version_note: Option<String>,
    restart_tried: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, start_pairing: bool) -> Self {
        style(&cc.egui_ctx);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (s, ctx) = (shared.clone(), cc.egui_ctx.clone());
        std::thread::spawn(move || {
            loop {
                let r = ctl::call(&Request::Status);
                {
                    let mut sh = s.lock().unwrap();
                    match r {
                        Ok(Reply::Status(st)) => {
                            sh.status = Some(*st);
                            sh.error = None;
                        }
                        Ok(Reply::Error { message }) => sh.error = Some(message),
                        Ok(_) => {}
                        Err(e) => {
                            sh.status = None;
                            sh.error = Some(e.to_string());
                        }
                    }
                }
                ctx.request_repaint();
                std::thread::sleep(Duration::from_millis(700));
            }
        });
        Self {
            shared,
            page: Page::Home,
            pairing: None,
            want_pairing: start_pairing,
            draft: None,
            rename: None,
            confirm_forget: None,
            start_at_login: service_enabled(),
            shot: std::env::var("HOMEPORT_SCREENSHOT").ok().map(|p| (p, 0)),
            remote: remote::RemoteUi::new(),
            version_note: None,
            restart_tried: false,
        }
    }

    /// Runs a request in the background and shows the outcome.
    /// After an update, the background program may still be the old version:
    /// ask it to restart into the new one (it does once no one is connected),
    /// or say what to do.
    fn check_version(&mut self, st: &Status) {
        let mine = own_version();
        if st.version == mine {
            self.version_note = None;
            return;
        }
        if version_parts(&st.version) > version_parts(mine) {
            self.version_note =
                Some(format!("Homeport was updated to {}. Close this window and open Homeport again.", st.version));
            return;
        }
        if st.session.is_some() {
            self.version_note = Some(format!(
                "Homeport {mine} is installed; it starts when {} disconnects.",
                st.session.as_ref().map(|s| s.device_name.as_str()).unwrap_or("the phone")
            ));
            self.restart_tried = false;
            return;
        }
        if !self.restart_tried {
            self.restart_tried = true;
            // 0.6 and later restart when asked; older ones don't know how.
            if matches!(ctl::call(&Request::Restart), Ok(Reply::Ok)) {
                self.version_note = Some(format!("Starting Homeport {mine}…"));
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_secs(2));
                    if ctl::call(&Request::Status).is_err() {
                        start_background();
                    }
                });
            } else {
                self.version_note = Some(format!(
                    "Homeport {mine} is installed, but the older {} is still running in the background. \
                     Restart this PC (or log out and back in) to finish.",
                    st.version
                ));
            }
        }
    }

    fn act(&self, ctx: &egui::Context, req: Request, ok_text: &str) {
        let (s, ctx, ok_text) = (self.shared.clone(), ctx.clone(), ok_text.to_string());
        s.lock().unwrap().busy = true;
        std::thread::spawn(move || {
            let r = ctl::call(&req);
            let mut sh = s.lock().unwrap();
            sh.busy = false;
            let t = now_f64();
            sh.toast = Some(match r {
                Ok(Reply::Error { message }) => (message, false, t),
                Err(e) => (e.to_string(), false, t),
                _ => (ok_text, true, t),
            });
            ctx.request_repaint();
        });
    }

    fn open_pairing(&mut self, status: &Status) {
        match ctl::call(&Request::StartPairing) {
            Ok(Reply::Pairing { code, short_code, .. }) => {
                let qr = qrcode::QrCode::new(code.as_bytes()).ok();
                self.pairing =
                    Some(Pairing { code, short: short_code, qr, paired_before: status.last_paired.clone(), done: None });
            }
            Ok(Reply::Error { message }) => self.toast(&message, false),
            Err(e) => self.toast(&e.to_string(), false),
            _ => {}
        }
    }

    fn toast(&self, text: &str, ok: bool) {
        self.shared.lock().unwrap().toast = Some((text.into(), ok, now_f64()));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some((path, frames)) = self.shot.as_mut() {
            if *frames == 0 {
                self.page = match std::env::var("HOMEPORT_PAGE").as_deref() {
                    Ok("phones") => Page::Phones,
                    Ok("remote") => Page::Remote,
                    Ok("settings") => Page::Settings,
                    Ok("activity") => Page::Activity,
                    Ok("help") => Page::Help,
                    _ => Page::Home,
                };
            }
            *frames += 1;
            ctx.request_repaint();
            // HOMEPORT_CONNECT=<pc id>: connect to that remote PC first (screenshots of the viewer).
            if *frames == 2
                && let Ok(id) = std::env::var("HOMEPORT_CONNECT")
            {
                self.remote.connect_id(&ctx, &id, "Screenshot");
            }
            let at: u32 = std::env::var("HOMEPORT_SCREENSHOT_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
            if *frames == at {
                let path = path.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
                    let mut out = format!("P6\n{} {}\n255\n", image.width(), image.height()).into_bytes();
                    for px in &image.pixels {
                        out.extend_from_slice(&[px.r(), px.g(), px.b()]);
                    }
                    let _ = std::fs::write(&path, out);
                    std::process::exit(0);
                })));
            }
        }
        let (status, error, toast, busy) = {
            let sh = self.shared.lock().unwrap();
            (sh.status.clone(), sh.error.clone(), sh.toast.clone(), sh.busy)
        };

        // Connected to another PC: it fills the window.
        if self.remote.viewing() {
            egui::CentralPanel::no_frame().show(ui, |ui| self.remote.view(ui));
            return;
        }

        egui::Panel::left("nav")
            .exact_size(200.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(ui.visuals().window_fill).inner_margin(Margin::same(14)))
            .show(ui, |ui| self.nav(ui, status.as_ref()));

        egui::CentralPanel::default_margins().show(ui, |ui| {
            // Using other PCs works even when this PC's own Homeport isn't running.
            if self.page == Page::Remote {
                let name = status.as_ref().map(|s| s.pc_name.clone()).unwrap_or_else(this_device_name);
                let me = status.as_ref().map(|s| s.pc_id.clone());
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_max_width(660.0);
                    self.remote.page(ui, &name, me.as_deref());
                });
                return;
            }
            let Some(st) = status.as_ref() else {
                not_running(ui, error.as_deref());
                return;
            };
            self.check_version(st);
            if let Some(note) = &self.version_note {
                card(ui, |ui| {
                    ui.label(RichText::new(note).color(WARN));
                });
                ui.add_space(8.0);
            }
            if self.want_pairing {
                self.want_pairing = false;
                self.open_pairing(st);
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.set_max_width(660.0);
                match self.page {
                    Page::Home => self.home(ui, st, busy),
                    Page::Phones => self.phones(ui, st),
                    Page::Remote => {}
                    Page::Settings => self.settings(ui, st, busy),
                    Page::Activity => activity(ui, st),
                    Page::Help => help(ui),
                }
            });
        });

        if let Some(st) = status.as_ref() {
            self.pairing_modal(&ctx, st);
            self.rename_modal(&ctx);
            self.forget_modal(&ctx);
        }

        if let Some((text, ok, at)) = toast
            && now_f64() - at < 4.0
        {
            egui::Area::new(egui::Id::unique("toast"))
                .anchor(egui::Align2::CENTER_BOTTOM, [100.0, -20.0])
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(if ok { GOOD } else { DANGER })
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(16, 10))
                        .show(ui, |ui| ui.label(RichText::new(text).color(Color32::WHITE)));
                });
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

// ------------------------------------------------------------------ pages --

impl App {
    fn nav(&mut self, ui: &mut egui::Ui, st: Option<&Status>) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            logo(ui, 30.0);
            ui.label(RichText::new("Homeport").size(22.0).strong());
        });
        ui.add_space(18.0);
        for (page, label) in [
            (Page::Home, "Home"),
            (Page::Phones, "Phones"),
            (Page::Remote, "Remote PCs"),
            (Page::Settings, "Settings"),
            (Page::Activity, "Activity"),
            (Page::Help, "Help"),
        ] {
            let selected = self.page == page;
            let text = RichText::new(label).size(16.0);
            let r = ui.add_sized([170.0, 36.0], egui::Button::selectable(selected, text));
            if r.clicked() {
                self.page = page;
                self.draft = None;
            }
            ui.add_space(2.0);
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if let Some(st) = st {
                ui.label(RichText::new(format!("Version {}", st.version)).small().weak());
                ui.label(RichText::new(&st.pc_name).small().weak());
            }
        });
    }

    fn home(&mut self, ui: &mut egui::Ui, st: &Status, busy: bool) {
        let ctx = ui.ctx().clone();
        ui.add_space(6.0);

        // The big status card.
        let (color, title, sub) = if let Some(s) = &st.session {
            (GOOD, format!("{} is controlling this PC", s.device_name), format!("Connected for {}", ago_short(s.since)))
        } else if !st.settings.accept_connections {
            (WARN, "Connections are paused".into(), "Paired phones can't connect until you allow connections again.".into())
        } else if st.devices.is_empty() {
            (ACCENT, "Pair your first phone".into(), "Install Homeport on your Android phone, then pair it with this PC.".into())
        } else {
            (ACCENT, "Ready for your phone".into(), "Open Homeport on your phone and tap this PC.".into())
        };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 7.0, color);
                ui.label(RichText::new(title).size(22.0).strong());
            });
            ui.label(RichText::new(sub).size(15.0));
            ui.add_space(8.0);
            if let Some(s) = &st.session {
                egui::Grid::new("session").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("Connection").weak());
                    ui.label(match (s.path.as_str(), s.rtt_ms) {
                        ("direct", Some(r)) => format!("Direct · {r} ms"),
                        ("relay", Some(r)) => format!("Through a relay · {r} ms"),
                        _ => "Connecting…".into(),
                    });
                    ui.end_row();
                    ui.label(RichText::new("Picture").weak());
                    ui.label(format!("{}×{} · {} fps · up to {:.1} Mbit/s", s.width, s.height, s.fps, s.kbps as f32 / 1000.0));
                    ui.end_row();
                    ui.label(RichText::new("Video chip").weak());
                    ui.label(&s.encoder);
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add(big_button("Send files…", ACCENT)).clicked() {
                        self.act(&ctx, Request::SendFiles { paths: vec![] }, "Choose the files to send.");
                    }
                    if ui.add(big_button("Disconnect", DANGER)).clicked() {
                        self.act(&ctx, Request::Disconnect, "Disconnected.");
                    }
                });
            } else if !st.settings.accept_connections {
                if ui.add(big_button("Allow connections", ACCENT)).clicked() {
                    let mut v = st.settings.clone();
                    v.accept_connections = true;
                    self.act(&ctx, Request::SetSettings { settings: v }, "Phones can connect again.");
                }
            } else if st.devices.is_empty() && ui.add(big_button("Pair a phone or PC", ACCENT)).clicked() {
                self.open_pairing(st);
            }
        });

        // Files on their way.
        if !st.transfers.is_empty() {
            ui.add_space(12.0);
            card(ui, |ui| {
                ui.label(RichText::new("Files").size(17.0).strong());
                for t in &st.transfers {
                    let what = if t.incoming {
                        format!("Receiving {} from {}", t.name, t.device_name)
                    } else {
                        format!("Sending {} to {}", t.name, t.device_name)
                    };
                    ui.label(what);
                    let frac = if t.total > 0 { t.done as f32 / t.total as f32 } else { 0.0 };
                    let id = t.id;
                    ui.horizontal(|ui| {
                        ui.add(egui::ProgressBar::new(frac).show_percentage());
                        if ui.button("Cancel").clicked() {
                            self.act(&ctx, Request::CancelTransfer { id }, "Cancelling that file.");
                        }
                    });
                }
            });
        }

        // Setup checklist.
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.label(RichText::new("Setup").size(17.0).strong());
            ui.add_space(6.0);
            check_row(ui, true, "Homeport is running", "It starts on its own when you log in.");
            check_row(
                ui,
                st.permission_remembered,
                "Screen sharing allowed",
                if st.permission_remembered {
                    "KDE remembers your permission, so phones connect without anyone at the PC."
                } else {
                    "Do this once while you're at the PC: KDE will ask, tick \"remember\" and click Allow."
                },
            );
            if !st.permission_remembered {
                ui.indent("perm", |ui| {
                    if ui.add_enabled(!busy, big_button("Allow screen sharing", ACCENT)).clicked() {
                        let all_screens = st.screens_connected > 1;
                        self.act(&ctx, Request::SetUpPermission { all_screens }, "Screen sharing is allowed.");
                    }
                    if busy {
                        ui.label(RichText::new("Waiting for you to answer KDE's window…").weak());
                    }
                });
                ui.add_space(4.0);
            }
            check_row(
                ui,
                !st.devices.is_empty(),
                "Phone paired",
                &if st.devices.is_empty() {
                    "Scan a code with the Homeport app to pair your phone.".to_string()
                } else {
                    format!("{} paired.", plural(st.devices.len(), "phone", "phones"))
                },
            );
            if !st.devices.is_empty() {
                ui.indent("pair", |ui| {
                    if ui.button("Pair another phone…").clicked() {
                        self.open_pairing(st);
                    }
                });
                ui.add_space(4.0);
            }
            let reach = st.network.relay.is_some();
            check_row(
                ui,
                reach,
                if reach { "Reachable from anywhere" } else { "Home network only" },
                if reach {
                    "Your phone can connect from anywhere. Everything is end-to-end encrypted."
                } else {
                    "Relays are off or unreachable: your phone can connect when it can reach this PC directly."
                },
            );
        });
    }

    fn phones(&mut self, ui: &mut egui::Ui, st: &Status) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Phones").size(24.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(big_button("Pair a phone or PC", ACCENT)).clicked() {
                    self.open_pairing(st);
                }
            });
        });
        ui.label("Only these phones can connect. Removing one blocks it right away.");
        ui.add_space(10.0);
        if st.devices.is_empty() {
            card(ui, |ui| {
                ui.label("No phones yet.");
            });
        }
        for d in &st.devices {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&d.name).size(18.0).strong());
                            if st.session.as_ref().is_some_and(|s| s.device_id == d.id) {
                                badge(ui, "Connected", GOOD);
                            }
                        });
                        let seen = d.last_seen.map(ago).unwrap_or_else(|| "never".into());
                        ui.label(RichText::new(format!("Paired {} · Last used {}", ago(d.paired_at), seen)).weak());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Remove").clicked() {
                            self.confirm_forget = Some((d.id.clone(), d.name.clone()));
                        }
                        if ui.button("Rename").clicked() {
                            self.rename = Some((d.id.clone(), d.name.clone()));
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, st: &Status, busy: bool) {
        let ctx = ui.ctx().clone();
        ui.label(RichText::new("Settings").size(24.0).strong());
        ui.add_space(8.0);
        let draft = self.draft.get_or_insert_with(|| st.settings.clone());

        card(ui, |ui| {
            ui.label(RichText::new("This PC").size(17.0).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Name shown on your phone");
                ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(220.0));
            });
            ui.checkbox(&mut draft.accept_connections, "Allow paired phones to connect");
            ui.checkbox(&mut draft.notifications, "Show a notification when a phone connects");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Highest picture quality");
                let mut mbit = draft.max_kbps as f32 / 1000.0;
                if ui.add(egui::Slider::new(&mut mbit, 2.0..=60.0).suffix(" Mbit/s").step_by(1.0)).changed() {
                    draft.max_kbps = (mbit * 1000.0) as u32;
                }
            });
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.label(RichText::new("Connecting from anywhere").size(17.0).strong());
            ui.checkbox(&mut draft.use_relays, "Use relays when a direct connection isn't possible");
            ui.label(
                RichText::new(
                    "Relays only pass along end-to-end encrypted data; they can't see your screen. \
                     Turned off, your phone can only connect when it can reach this PC directly. \
                     Changing this restarts Homeport.",
                )
                .weak(),
            );
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.label(RichText::new("Updates").size(17.0).strong());
            ui.checkbox(&mut draft.auto_update, "Install updates by themselves");
            ui.label(
                RichText::new(format!(
                    "Version {}. New versions install while no one is connected, and Homeport restarts by itself.",
                    st.version
                ))
                .weak(),
            );
            if let Some(u) = &st.update_status {
                ui.label(u);
            }
        });
        ui.add_space(10.0);
        let changed = *draft != st.settings;
        let draft_now = draft.clone();
        ui.horizontal(|ui| {
            if ui.add_enabled(changed, big_button("Save", ACCENT)).clicked() {
                self.act(&ctx, Request::SetSettings { settings: draft_now }, "Settings saved.");
                self.draft = None;
            }
            if changed && ui.button("Undo changes").clicked() {
                self.draft = None;
            }
        });

        ui.add_space(14.0);
        card(ui, |ui| {
            ui.label(RichText::new("Screen sharing permission").size(17.0).strong());
            ui.label(if st.permission_remembered {
                "KDE remembers that Homeport may share the screen and control the mouse and keyboard."
            } else {
                "Not allowed yet. Click below while you're at the PC and answer KDE's window."
            });
            if let Some(m) = &st.permission_message {
                ui.label(RichText::new(m).weak());
            }
            if st.screens_connected > 1 {
                ui.add_space(4.0);
                ui.label(if st.all_screens {
                    format!(
                        "This PC has {} screens and all of them are shared: phones and other PCs pick one from their menu.",
                        st.screens_connected
                    )
                } else {
                    format!(
                        "This PC has {} screens. To switch between them from a phone or another PC, share all of them: \
                         click below, then in KDE's window select every screen, tick \"remember\" and click Allow.",
                        st.screens_connected
                    )
                });
                if !st.all_screens && ui.add_enabled(!busy, egui::Button::new("Share all screens")).clicked() {
                    self.act(&ctx, Request::SetUpPermission { all_screens: true }, "All screens are shared.");
                }
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new("Ask KDE now")).clicked() {
                    let all_screens = st.all_screens;
                    self.act(&ctx, Request::SetUpPermission { all_screens }, "Screen sharing is allowed.");
                }
                if st.permission_remembered && ui.button("Forget permission").clicked() {
                    self.act(&ctx, Request::ResetPermission, "Permission forgotten. KDE will ask again.");
                }
            });
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.label(RichText::new("Startup").size(17.0).strong());
            if let Some(mut on) = self.start_at_login
                && ui.checkbox(&mut on, "Start Homeport when I log in").changed()
            {
                let ok = set_start_at_login(on);
                if ok {
                    self.start_at_login = Some(on);
                } else {
                    self.toast("Couldn't change the startup setting.", false);
                }
            }
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.label(RichText::new("Details").size(17.0).strong());
            egui::Grid::new("details").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("Video chips").weak());
                ui.label(if st.encoders.is_empty() { "Checking…".into() } else { st.encoders.join("\n") });
                ui.end_row();
                ui.label(RichText::new("Relay").weak());
                ui.label(st.network.relay.clone().unwrap_or_else(|| "none".into()));
                ui.end_row();
                ui.label(RichText::new("PC id").weak());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(short_id(&st.pc_id)).monospace());
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(st.pc_id.clone());
                    }
                });
                ui.end_row();
            });
        });
    }
}

// ----------------------------------------------------------------- modals --

impl App {
    fn pairing_modal(&mut self, ctx: &egui::Context, st: &Status) {
        let Some(p) = self.pairing.as_mut() else { return };
        if p.done.is_none()
            && let Some(lp) = &st.last_paired
            && p.paired_before.as_ref() != Some(lp)
        {
            p.done = Some(lp.0.clone());
        }
        let (mut close, mut cancel, mut again) = (false, false, false);
        let r = egui::Modal::new(egui::Id::unique("pairing")).show(ctx, |ui| {
            ui.set_width(420.0);
            if let Some(name) = &p.done {
                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    status_mark(ui, true, 56.0);
                    ui.label(RichText::new(format!("{name} is paired")).size(20.0).strong());
                    ui.label("Tap this PC in the Homeport app to connect.");
                    ui.add_space(12.0);
                    if ui.add(big_button("Done", ACCENT)).clicked() {
                        close = true;
                    }
                });
                return;
            }
            ui.label(RichText::new("Pair a phone or PC").size(20.0).strong());
            ui.label("In the Homeport app on your phone, tap Add PC, then Scan code.");
            ui.add_space(8.0);
            match st.pairing_secs_left {
                Some(left) => {
                    ui.vertical_centered(|ui| {
                        if let Some(qr) = &p.qr {
                            draw_qr(ui, qr, 300.0);
                        }
                        ui.label(RichText::new(format!("Code expires in {}:{:02}", left / 60, left % 60)).weak());
                    });
                    ui.add_space(6.0);
                    ui.collapsing("Can't scan? Type the code instead", |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut p.code.as_str())
                                .desired_width(f32::INFINITY)
                                .font(egui::TextStyle::Monospace),
                        );
                        if ui.button("Copy code").clicked() {
                            ui.ctx().copy_text(p.code.clone());
                        }
                    });
                    if !p.short.is_empty() {
                        ui.add_space(6.0);
                        ui.label("Pairing another PC or handheld? In Homeport there, choose Remote PCs → Add a PC and type:");
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(&p.short).size(28.0).strong().monospace());
                        });
                    }
                }
                None => {
                    ui.label("This code has expired or was used.");
                    if ui.button("Make a new code").clicked() {
                        again = true;
                    }
                }
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if r.should_close() && !close {
            if self.pairing.as_ref().is_some_and(|p| p.done.is_some()) {
                close = true;
            } else {
                cancel = true;
            }
        }
        if cancel {
            let _ = ctl::call(&Request::CancelPairing);
            self.pairing = None;
        } else if close {
            self.pairing = None;
        } else if again {
            self.open_pairing(st);
        }
    }

    fn rename_modal(&mut self, ctx: &egui::Context) {
        let Some((id, name)) = self.rename.as_mut() else { return };
        let mut done = None;
        egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
            ui.label(RichText::new("Rename phone").size(18.0).strong());
            let r = ui.add(egui::TextEdit::singleline(name).desired_width(280.0));
            r.request_focus();
            ui.horizontal(|ui| {
                if ui.add(big_button("Save", ACCENT)).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        match done {
            Some(true) => {
                let req = Request::Rename { id: id.clone(), name: name.clone() };
                self.rename = None;
                self.act(ctx, req, "Renamed.");
            }
            Some(false) => self.rename = None,
            None => {}
        }
    }

    fn forget_modal(&mut self, ctx: &egui::Context) {
        let Some((id, name)) = self.confirm_forget.clone() else { return };
        let mut done = None;
        egui::Modal::new(egui::Id::unique("forget")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(format!("Remove {name}?")).size(18.0).strong());
            ui.label("It will be disconnected and can't connect again until you pair it again.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(big_button("Remove", DANGER)).clicked() {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if let Some(yes) = done {
            self.confirm_forget = None;
            if yes {
                self.act(ctx, Request::Forget { id }, &format!("{name} was removed."));
            }
        }
    }
}

// ----------------------------------------------------------- small pieces --

fn activity(ui: &mut egui::Ui, st: &Status) {
    ui.label(RichText::new("Activity").size(24.0).strong());
    ui.label("What happened recently on this PC.");
    ui.add_space(8.0);
    card(ui, |ui| {
        if st.log.is_empty() {
            ui.label("Nothing yet.");
        }
        for line in st.log.iter().rev() {
            ui.horizontal(|ui| {
                ui.add_sized([100.0, 18.0], egui::Label::new(RichText::new(ago(line.at)).weak()));
                ui.label(&line.text);
            });
        }
    });
}

fn help(ui: &mut egui::Ui) {
    ui.label(RichText::new("Help").size(24.0).strong());
    ui.add_space(8.0);
    card(ui, |ui| {
        ui.label(RichText::new("Controls on the phone").size(17.0).strong());
        egui::Grid::new("controls").num_columns(2).spacing([24.0, 6.0]).striped(true).show(ui, |ui| {
            for (a, b) in [
                ("Slide one finger", "Move the cursor (trackpad mode)"),
                ("Tap", "Left click"),
                ("Double tap, hold and drag", "Drag or select"),
                ("Two-finger tap", "Right click"),
                ("Three-finger tap", "Middle click"),
                ("Two-finger slide", "Scroll"),
                ("Pinch", "Zoom the picture; two fingers then move it"),
                ("Touch mode", "Tap or drag exactly where you want"),
                ("Keyboard button", "Phone keyboard plus Esc, Ctrl, Alt, arrows and F-keys"),
                ("Back button", "Show or hide the toolbar"),
            ] {
                ui.label(RichText::new(a).strong());
                ui.label(b);
                ui.end_row();
            }
        });
    });
    ui.add_space(10.0);
    card(ui, |ui| {
        ui.label(RichText::new("Clipboard and files").size(17.0).strong());
        for t in [
            "Text copied on the PC goes straight to the phone's clipboard while it's connected.",
            "Text copied on the phone comes to the PC when the phone connects.",
            "Send files to the phone with \"Send files…\" on Home or in the tray menu, while it's connected.",
            "Files from the phone land in the Homeport folder inside your Downloads. The phone can send them from its toolbar or from Android's Share menu.",
        ] {
            ui.label(format!("• {t}"));
        }
    });
    ui.add_space(10.0);
    card(ui, |ui| {
        ui.label(RichText::new("If something doesn't work").size(17.0).strong());
        for t in [
            "The phone says screen sharing isn't allowed: on Home, click \"Allow screen sharing\" and answer KDE's window.",
            "The phone can't reach the PC: check the PC is on, logged in to Desktop Mode, and Homeport shows \"Ready\".",
            "The picture is choppy away from home: pick a lower quality in the phone's toolbar.",
            "Lost your phone: remove it under Phones. It's blocked right away.",
        ] {
            ui.label(format!("• {t}"));
        }
    });
}

fn not_running(ui: &mut egui::Ui, error: Option<&str>) {
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        logo(ui, 64.0);
        ui.add_space(10.0);
        ui.label(RichText::new("Homeport isn't running").size(22.0).strong());
        if let Some(e) = error {
            ui.label(RichText::new(e).weak());
        }
        ui.add_space(10.0);
        if ui.add(big_button("Start Homeport", ACCENT)).clicked() {
            start_background();
        }
    });
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let fill = if ui.visuals().dark_mode { Color32::from_gray(34) } else { Color32::from_gray(252) };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
}

/// A round status mark: green with a tick when done, an amber ring when not.
fn status_mark(ui: &mut egui::Ui, done: bool, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = size * 0.45;
    if done {
        p.circle_filled(c, r, GOOD);
        let s = size / 20.0;
        let pts = [c + Vec2::new(-4.5 * s, 0.2 * s), c + Vec2::new(-1.2 * s, 3.5 * s), c + Vec2::new(4.8 * s, -3.4 * s)];
        p.line_segment([pts[0], pts[1]], Stroke::new(2.2 * s, Color32::WHITE));
        p.line_segment([pts[1], pts[2]], Stroke::new(2.2 * s, Color32::WHITE));
    } else {
        p.circle_stroke(c, r - 1.0, Stroke::new(2.0, WARN));
    }
}

fn check_row(ui: &mut egui::Ui, done: bool, title: &str, detail: &str) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.add_space(2.0);
            status_mark(ui, done, 20.0);
        });
        ui.vertical(|ui| {
            ui.label(RichText::new(title).strong());
            ui.label(RichText::new(detail).weak());
        });
    });
    ui.add_space(4.0);
}

fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| ui.label(RichText::new(text).small().color(Color32::WHITE)));
}

fn big_button(text: &str, color: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(15.0).color(Color32::WHITE))
        .fill(color)
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(120.0, 34.0))
}

fn draw_qr(ui: &mut egui::Ui, qr: &qrcode::QrCode, size: f32) {
    let n = qr.width();
    let quiet = 3;
    let cells = n + quiet * 2;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), Color32::WHITE);
    let cell = size / cells as f32;
    for y in 0..n {
        for x in 0..n {
            if qr[(x, y)] == qrcode::Color::Dark {
                let min = rect.min + Vec2::new((x + quiet) as f32 * cell, (y + quiet) as f32 * cell);
                p.rect_filled(egui::Rect::from_min_size(min, Vec2::splat(cell + 0.5)), 0.0, Color32::BLACK);
            }
        }
    }
}

/// Draws the Homeport mark: a screen with a pointer, on a blue tile.
fn logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();
    let s = size / 64.0;
    let at = |x: f32, y: f32| rect.min + Vec2::new(x * s, y * s);
    p.rect_filled(egui::Rect::from_min_max(at(2.0, 2.0), at(62.0, 62.0)), CornerRadius::same((14.0 * s) as u8), ACCENT);
    p.rect_stroke(
        egui::Rect::from_min_max(at(12.0, 15.0), at(52.0, 42.0)),
        CornerRadius::same((3.5 * s) as u8),
        Stroke::new(4.0 * s, Color32::WHITE),
        egui::StrokeKind::Middle,
    );
    p.line_segment([at(26.0, 48.0), at(38.0, 48.0)], Stroke::new(4.0 * s, Color32::WHITE));
    // Pointer arrow (head and tail drawn separately, both convex).
    p.add(egui::Shape::convex_polygon(
        vec![at(28.0, 20.0), at(41.0, 28.0), at(34.5, 30.0), at(29.5, 34.5)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    p.line_segment([at(33.0, 29.0), at(37.5, 37.0)], Stroke::new(3.0 * s, Color32::WHITE));
}

fn style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.visuals.selection.bg_fill = ACCENT;
        style.visuals.hyperlink_color = ACCENT;
        for w in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
        ] {
            w.corner_radius = CornerRadius::same(8);
        }
        if let Some(t) = style.text_styles.get_mut(&egui::TextStyle::Body) {
            t.size = 15.0;
        }
        if let Some(t) = style.text_styles.get_mut(&egui::TextStyle::Button) {
            t.size = 15.0;
        }
    });
}

/// Starts the background program: the systemd service (so it can restart
/// itself after an update), or else a new Flatpak sandbox (flatpak-spawn) so it
/// keeps running after this window closes.
fn start_background() {
    if homeport_control::flatpak_id().is_some() {
        let as_service = std::process::Command::new("homeport")
            .args(["service", "start"])
            .status()
            .is_ok_and(|s| s.success());
        if !as_service {
            let _ = std::process::Command::new("flatpak-spawn").args(["homeport", "run"]).spawn();
        }
    } else {
        let _ = std::process::Command::new("systemctl").args(["--user", "start", SERVICE]).status();
    }
}

/// "0.6" → (0, 6), for comparing versions.
fn version_parts(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.trim().parse().unwrap_or(0)).collect()
}

/// This window's version, shown as two parts like the service's.
fn own_version() -> &'static str {
    concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"))
}

fn set_start_at_login(on: bool) -> bool {
    let mut cmd = if homeport_control::flatpak_id().is_some() {
        let mut c = std::process::Command::new("homeport");
        c.args(["autostart", if on { "on" } else { "off" }]);
        c
    } else {
        let mut c = std::process::Command::new("systemctl");
        c.args(["--user", if on { "enable" } else { "disable" }, SERVICE]);
        c
    };
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn service_enabled() -> Option<bool> {
    if homeport_control::flatpak_id().is_some() {
        let text = std::fs::read_to_string(homeport_control::autostart_file()).unwrap_or_default();
        return Some(text.trim() == "on");
    }
    let out = std::process::Command::new("systemctl").args(["--user", "is-enabled", SERVICE]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim() == "enabled")
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// This device's name for others when its own Homeport isn't running.
fn this_device_name() -> String {
    std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "PC".into())
}

fn now_f64() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn ago_short(t: u64) -> String {
    let d = now_secs().saturating_sub(t);
    match d {
        0..=59 => format!("{d} s"),
        60..=3599 => format!("{} min", d / 60),
        3600..=86_399 => format!("{} h {} min", d / 3600, (d % 3600) / 60),
        _ => format!("{} days", d / 86_400),
    }
}

fn ago(t: u64) -> String {
    let d = now_secs().saturating_sub(t);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", d / 86_400),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn short_id(id: &str) -> String {
    if id.len() > 16 { format!("{}…{}", &id[..8], &id[id.len() - 8..]) } else { id.into() }
}
