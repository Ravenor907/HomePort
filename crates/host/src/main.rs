//! Homeport for the PC: lets a paired phone see and control this SteamOS PC.

mod actions;
mod audio;
mod autostart;
mod capture;
mod clipboard;
mod config;
mod control;
mod files;
mod portal;
mod gamemode;
mod gamepad;
mod hostjob;
mod screen;
mod server;
mod shortcuts;
mod textfocus;
mod tray;
mod update;
mod mic;
mod mute;
mod video;
mod wake;

use anyhow::Result;
use config::{PairedList, Paths};

const HELP: &str = "\
Homeport — control this PC from your phone

Usage:
  homeport run              Wait for phones (normally started at login)
  homeport pair             Show a QR code to pair a new phone (valid 10 minutes)
  homeport devices          List paired phones
  homeport forget <name>    Unpair a phone (name or the start of its id)
  homeport autostart on|off Start at login or not (Flatpak)
  homeport service start|restart  Start the background service now (Flatpak)
  homeport update           Install a new version now, if there is one (Flatpak)
  homeport textfocus on|off|status  Open the phone's keyboard by itself when a text box on the PC needs it (KDE)
  homeport quit             Stop the background program
  homeport doctor           Check that this PC has everything Homeport needs
  homeport id               Print this PC's public id
  homeport selftest         Compress a test picture for 3 seconds and report speed
  homeport devlog           Show the end of the developer log (detailed notes for finding problems)
";

#[tokio::main]
async fn main() {
    init_logging();
    if let Err(e) = real_main().await {
        eprintln!("Homeport: {e:#}");
        std::process::exit(1);
    }
}

/// The system log gets the usual messages; the developer log (`homeport devlog`)
/// also gets Homeport's detailed ones, so problems can be traced afterwards.
fn init_logging() {
    use tracing_subscriber::{EnvFilter, Layer, layer::SubscriberExt, util::SubscriberInitExt};
    let console = tracing_subscriber::fmt::layer().with_target(false).with_filter(
        EnvFilter::try_from_default_env().unwrap_or_else(|_| "homeport=info,iroh=warn".into()),
    );
    let file = Paths::new().ok().and_then(|p| homeport_proto::devlog::DevLog::open(p.devlog(), DEVLOG_BYTES).ok()).map(|log| {
        let log: &'static homeport_proto::devlog::DevLog = Box::leak(Box::new(log));
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(move || log.entry())
            .with_filter(EnvFilter::new("info,homeport=debug,homeport_host=debug,homeport_control=debug,iroh=warn"))
    });
    tracing_subscriber::registry().with(console).with(file).init();
}

const DEVLOG_BYTES: u64 = 8 << 20;

async fn real_main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = Paths::new()?;
    match args.first().map(String::as_str) {
        Some("run") => {
            // One copy at a time (it may be started both as a service and from
            // the window). A copy that is handing over to this one (after an
            // update) leaves within moments, so wait a little for that.
            let mut waited = 0;
            while homeport_control::call(&homeport_control::Request::Status).is_ok() {
                if waited >= 40 {
                    println!("Homeport is already running.");
                    return Ok(());
                }
                waited += 1;
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            let settings = config::load_settings(&paths)?;
            let server = server::bind(paths, settings).await?;
            let s = server.clone();
            tokio::spawn(control::serve(server.clone()));
            tokio::spawn(tray::run(server.clone()));
            tokio::spawn(autostart::first_run());
            {
                let server = server.clone();
                tokio::spawn(async move { textfocus::first_run(&server.focus).await });
            }
            tokio::spawn(update::run(server.clone()));
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            tokio::select! {
                r = s.run() => r?,
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
                server.disconnect("Homeport on the PC was stopped.").await;
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                server.endpoint.close().await;
            })
            .await;
            let _ = std::fs::remove_file(homeport_control::socket_path());
            std::process::exit(0);
        }
        Some("pair") => pair(&paths),
        Some("autostart") => match args.get(1).map(String::as_str) {
            Some("on") => autostart::set(true).await,
            Some("off") => autostart::set(false).await,
            _ => anyhow::bail!("say on or off: homeport autostart on|off"),
        },
        Some("service") => match args.get(1).map(String::as_str) {
            Some("start") => autostart::service_now(false).await,
            // A running copy restarts itself (systemd can't stop a Flatpak app);
            // otherwise the service is started.
            Some("restart") => match homeport_control::call(&homeport_control::Request::Restart) {
                Ok(homeport_control::Reply::Ok) => Ok(()),
                Ok(homeport_control::Reply::Error { message }) => anyhow::bail!(message),
                _ => autostart::service_now(false).await,
            },
            // Whether this command runs as part of the service (for tests).
            Some("check") => {
                println!("{}", if autostart::running_as_service().await { "service" } else { "not the service" });
                Ok(())
            }
            _ => anyhow::bail!("say start or restart: homeport service start|restart"),
        },
        Some("textfocus") => {
            match args.get(1).map(String::as_str) {
                Some("on") => println!("{}", textfocus::set(true).await?),
                Some("off") => println!("{}", textfocus::set(false).await?),
                Some("status") => {}
                _ => anyhow::bail!("say on, off or status: homeport textfocus on|off|status"),
            }
            // A running Homeport looks at KDE's setting again.
            let _ = homeport_control::call(&homeport_control::Request::TextFocusRefresh);
            println!("{}", textfocus::status_line().await);
            Ok(())
        }
        Some("quit") => {
            // Nothing to do if it isn't running.
            let _ = homeport_control::call(&homeport_control::Request::Quit);
            Ok(())
        }
        Some("update") => {
            update::install_now().await?;
            println!("Done. Homeport restarts into the new version when no one is connected.");
            Ok(())
        }
        Some("devices") => {
            let list = PairedList::load(&paths)?;
            if list.devices.is_empty() {
                println!("No phones are paired. Run `homeport pair` to add one.");
            }
            for d in list.devices {
                println!("{}  (id {}…)", d.name, &d.id[..d.id.len().min(12)]);
            }
            Ok(())
        }
        Some("forget") => {
            let key = args.get(1).map(String::as_str).unwrap_or("");
            anyhow::ensure!(!key.is_empty(), "say which phone: homeport forget <name>");
            let mut list = PairedList::load(&paths)?;
            let gone = list.remove(key);
            list.save(&paths)?;
            if gone.is_empty() {
                println!("No paired phone matches \"{key}\".");
            }
            for d in gone {
                println!("Unpaired {}. It can no longer connect.", d.name);
            }
            Ok(())
        }
        Some("doctor") => doctor(&paths).await,
        Some("selftest") => selftest().await,
        Some("devlog") => {
            let log = paths.devlog();
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            for l in &lines[lines.len().saturating_sub(200)..] {
                println!("{l}");
            }
            eprintln!("(the last 200 lines of {}; older lines are in dev.log.1)", log.display());
            Ok(())
        }
        Some("id") => {
            println!("{}", server::host_id(&paths)?);
            Ok(())
        }
        _ => {
            print!("{HELP}");
            Ok(())
        }
    }
}

fn pair(paths: &Paths) -> Result<()> {
    let (code, short) = control::new_offer(paths, &server::host_id(paths)?.to_string())?;
    let qr = qrcode::QrCode::new(code.as_bytes())?;
    let art = qr
        .render::<qrcode::render::unicode::Dense1x2>()
        .dark_color(qrcode::render::unicode::Dense1x2::Light)
        .light_color(qrcode::render::unicode::Dense1x2::Dark)
        .quiet_zone(true)
        .build();
    println!("{art}");
    println!("Scan this with the Homeport app on your phone (Add PC → Scan code).");
    println!("Or type this code in the app:\n\n  {code}\n");
    println!("On another PC or handheld (Homeport → Remote PCs → Add a PC), type:  {short}\n");
    println!("The code works once, for the next 10 minutes. `homeport run` must be running.");
    Ok(())
}

async fn doctor(paths: &Paths) -> Result<()> {
    let ok = |b: bool| if b { "ok     " } else { "MISSING" };
    let have = |cmd: &str| {
        std::process::Command::new("sh")
            .args(["-c", &format!("command -v {cmd}")])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    println!("{} ffmpeg (video compression)", ok(have("ffmpeg")));
    println!("{} notify-send (PC notifications)", ok(have("notify-send")));
    println!("{}", textfocus::status_line().await);
    println!("\nVideo encoders:");
    for (e, r) in video::probe_encoders().await {
        match r {
            Ok(()) => println!("  works        {}", e.label),
            Err(err) => println!("  unavailable  {} — {err:#}", e.label),
        }
    }
    let list = PairedList::load(paths)?;
    println!("\nPaired phones: {}", list.devices.len());
    println!(
        "Screen permission remembered: {}",
        if paths.restore_token().exists() { "yes" } else { "not yet (asked on first connection)" }
    );
    println!("This PC's id: {}", server::host_id(paths)?);
    Ok(())
}

async fn selftest() -> Result<()> {
    use std::time::{Duration, Instant};
    let working: Vec<_> = video::probe_encoders()
        .await
        .into_iter()
        .filter_map(|(e, r)| r.ok().map(|_| e))
        .collect();
    for enc in &working {
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let p = video::Pipeline::start(
            &video::PipelineConfig {
                source: video::Source::TestPattern,
                width: 1920,
                height: 1080,
                bitrate_kbps: 12_000,
                fps: 60,
                encoder: enc,
            },
            tx,
        )
        .await?;
        let start = Instant::now();
        let (mut frames, mut keys, mut bytes, mut first) = (0u32, 0u32, 0usize, None);
        while start.elapsed() < Duration::from_secs(3) {
            match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
                Ok(Some(f)) => {
                    first.get_or_insert(start.elapsed());
                    frames += 1;
                    keys += f.keyframe as u32;
                    bytes += f.data.len();
                }
                Ok(None) => break,
                Err(_) => {}
            }
        }
        p.stop().await;
        println!(
            "{:<44} {:>4} frames ({:.0} fps), {} full pictures, {:.1} Mbit/s, first frame after {} ms",
            enc.label,
            frames,
            frames as f64 / 3.0,
            keys,
            bytes as f64 * 8.0 / 3.0 / 1e6,
            first.map(|d| d.as_millis()).unwrap_or(0)
        );
    }
    Ok(())
}
