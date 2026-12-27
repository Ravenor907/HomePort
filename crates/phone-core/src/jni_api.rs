//! Functions the Android app calls (class `app.homeport.Core`).
//! Handles are raw pointers to boxed Rust objects, passed to Kotlin as `long`.

use crate::client::{Client, ConnectOptions, Session};
use homeport_proto::{ClientMsg, Codec, InputEvent};
use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, jbyteArray, jfloat, jint, jlong, jstring};
use std::os::fd::FromRawFd;
use std::time::Duration;

fn throw(env: &mut JNIEnv, msg: impl std::fmt::Display) {
    let _ = env.throw_new("java/lang/IllegalStateException", msg.to_string());
}

fn string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

/// # Safety
/// `h` must be a live handle from `create`.
unsafe fn client<'a>(h: jlong) -> Option<&'a Client> {
    unsafe { (h as *const Client).as_ref() }
}

/// # Safety
/// `s` must be a live handle from `connect`.
unsafe fn session<'a>(s: jlong) -> Option<&'a Session> {
    unsafe { (s as *const Session).as_ref() }
}

/// Starts the developer log (`<dir>/core.log`). Does nothing the second time.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_initLog<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, dir: JString<'l>) {
    use tracing_subscriber::{EnvFilter, Layer, layer::SubscriberExt, util::SubscriberInitExt};
    static ONCE: std::sync::Once = std::sync::Once::new();
    let dir = string(&mut env, &dir);
    ONCE.call_once(|| {
        let Ok(log) = homeport_proto::devlog::DevLog::open(std::path::Path::new(&dir).join("core.log"), 2 << 20) else {
            return;
        };
        let log: &'static homeport_proto::devlog::DevLog = Box::leak(Box::new(log));
        let layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(move || log.entry())
            .with_filter(EnvFilter::new("info,homeport=debug,homeport_phone_core=debug,homeport_proto=debug,iroh=warn"));
        let _ = tracing_subscriber::registry().with(layer).try_init();
        tracing::info!("core log started");
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_generateKey<'l>(mut env: JNIEnv<'l>, _: JClass<'l>) -> jbyteArray {
    match env.byte_array_from_slice(&crate::generate_key()) {
        Ok(a) => a.into_raw(),
        Err(e) => {
            throw(&mut env, e);
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_create<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    secret: JByteArray<'l>,
) -> jlong {
    let r = (|| -> anyhow::Result<Client> {
        let bytes = env.convert_byte_array(&secret)?;
        let key: [u8; 32] = bytes.try_into().map_err(|_| anyhow::anyhow!("key must be 32 bytes"))?;
        Client::new(key)
    })();
    match r {
        Ok(c) => Box::into_raw(Box::new(c)) as jlong,
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_destroy<'l>(_: JNIEnv<'l>, _: JClass<'l>, h: jlong) {
    if h != 0 {
        drop(unsafe { Box::from_raw(h as *mut Client) });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_myId<'l>(env: JNIEnv<'l>, _: JClass<'l>, h: jlong) -> jstring {
    let id = unsafe { client(h) }.map(|c| c.id()).unwrap_or_default();
    env.new_string(id).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Remembers where a PC is (comma-separated "ip:…" / "relay:…" entries from
/// `remoteAddrs`), so the next connect goes straight there instead of looking
/// the PC up on the internet. Never throws: a bad stored address just means a
/// normal lookup.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_seedAddrs<'l>(
    mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong, host_id: JString<'l>, addrs: JString<'l>,
) {
    let host_id = string(&mut env, &host_id);
    let addrs = string(&mut env, &addrs);
    let list: Vec<String> = addrs.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
    if let Some(c) = unsafe { client(h) }
        && let Err(e) = c.seed_addrs(&host_id, &list)
    {
        tracing::warn!("seeding {host_id}: {e:#}");
    }
}

/// Where a PC is right after connecting: comma-separated "ip:host:port" and
/// "relay:url" entries, to keep for `seedAddrs`. Empty when unknown.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_remoteAddrs<'l>(
    mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong, host_id: JString<'l>,
) -> jstring {
    let host_id = string(&mut env, &host_id);
    let addrs = unsafe { client(h) }.map(|c| c.remote_addrs(&host_id)).unwrap_or_default();
    env.new_string(addrs.join(",")).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Returns "id\nname\nkind" (kind: "pc" or "helper"), or throws with a plain-words reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_pair<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    code: JString<'l>,
    name: JString<'l>,
) -> jstring {
    let (code, name) = (string(&mut env, &code), string(&mut env, &name));
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return std::ptr::null_mut();
    };
    match c.pair(&code, &name) {
        Ok(p) => env
            .new_string(format!("{}\n{}\n{}", p.id, p.name, if p.helper { "helper" } else { "pc" }))
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_app_homeport_Core_connect<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    host_id: JString<'l>,
    name: JString<'l>,
    max_w: jint,
    max_h: jint,
    kbps: jint,
    fps: jint,
    hevc: jboolean,
    cache_dir: JString<'l>,
    mute_pc: jboolean,
    within_ms: jint,
) -> jlong {
    let (host_id, name) = (string(&mut env, &host_id), string(&mut env, &name));
    let cache_dir = std::path::PathBuf::from(string(&mut env, &cache_dir));
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return 0;
    };
    let mut codecs = vec![];
    if hevc != 0 {
        codecs.push(Codec::Hevc);
    }
    codecs.push(Codec::H264);
    let opts = ConnectOptions {
        device_name: name,
        max_width: max_w.max(16) as u32,
        max_height: max_h.max(16) as u32,
        bitrate_kbps: kbps.max(500) as u32,
        fps: fps.clamp(10, 120) as u32,
        codecs,
        cache_dir,
        draws_cursor: true,
        audio: true,
        mute_pc: mute_pc != 0,
        fetches_files: true,
    };
    match c.connect_within(&host_id, opts, std::time::Duration::from_millis(within_ms.max(1000) as u64)) {
        Ok(s) => Box::into_raw(Box::new(s)) as jlong,
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            0
        }
    }
}

/// Opens a files-only connection (the Share menu). Returns a session handle.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_connectFiles<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    host_id: JString<'l>,
) -> jlong {
    let host_id = string(&mut env, &host_id);
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return 0;
    };
    match c.connect_files(&host_id) {
        Ok(s) => Box::into_raw(Box::new(s)) as jlong,
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            0
        }
    }
}

/// Opens a connection for fetching files on its own: the PC keeps files waiting
/// for a phone that fetches them itself (caps::FETCH), and a file goes on even
/// after the remote-control session ends. Returns a session handle.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_fetchFiles<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    host_id: JString<'l>,
    cache_dir: JString<'l>,
) -> jlong {
    let host_id = string(&mut env, &host_id);
    let cache_dir = std::path::PathBuf::from(string(&mut env, &cache_dir));
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return 0;
    };
    match c.fetch_files(&host_id, cache_dir) {
        Ok(s) => Box::into_raw(Box::new(s)) as jlong,
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            0
        }
    }
}

/// Asks the PC to open its file picker and send what is chosen to this phone.
/// Only sent to PCs that list FEATURE_PICK_FILES.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_pickFiles<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong) {
    if let Some(s) = unsafe { session(s) } {
        s.pick_files();
    }
}

/// Cancels a file transfer by its id (see Event.Transfer), incoming or outgoing.
/// The side that cancels is told "Cancelled"; does nothing when it is already over.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_cancelTransfer<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, id: jint) {
    if let Some(s) = unsafe { session(s) } {
        s.cancel(id.max(0) as u32);
    }
}

/// Sends a file to the PC. Takes ownership of `fd` (the app detaches it).
/// Returns the transfer id, or 0 if there is no session.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_sendFile<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    s: jlong,
    fd: jint,
    name: JString<'l>,
    size: jlong,
) -> jint {
    let name = string(&mut env, &name);
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    match unsafe { session(s) } {
        Some(s) => s.send_file(file, &name, size.max(0) as u64) as jint,
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_clipboard<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, s: jlong, text: JString<'l>) {
    let text = string(&mut env, &text);
    if let Some(s) = unsafe { session(s) } {
        s.clipboard(text);
    }
}

/// Next event as bytes (see `encode_event`), or null after `timeout_ms`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_nextEvent<'l>(
    env: JNIEnv<'l>,
    _: JClass<'l>,
    s: jlong,
    timeout_ms: jint,
) -> jbyteArray {
    let Some(s) = (unsafe { session(s) }) else { return std::ptr::null_mut() };
    match s.next_event(Duration::from_millis(timeout_ms.max(0) as u64)) {
        Some(ev) => env
            .byte_array_from_slice(&crate::encode_event(&ev))
            .map(|a| a.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

/// Next Opus packet of the PC's sound, or null after `timeout_ms`. Called from
/// the app's audio thread, which must stop before `disconnect`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_nextAudio<'l>(
    env: JNIEnv<'l>,
    _: JClass<'l>,
    s: jlong,
    timeout_ms: jint,
) -> jbyteArray {
    let Some(s) = (unsafe { session(s) }) else { return std::ptr::null_mut() };
    match s.next_audio(Duration::from_millis(timeout_ms.max(0) as u64)) {
        Some(p) => env.byte_array_from_slice(&p).map(|a| a.into_raw()).unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

fn input(s: jlong, ev: InputEvent) {
    if let Some(s) = unsafe { session(s) } {
        s.input(ev);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_pointerMove<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, dx: jfloat, dy: jfloat) {
    input(s, InputEvent::PointerMove { dx, dy });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_pointerTo<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, x: jfloat, y: jfloat) {
    input(s, InputEvent::PointerTo { x, y });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_button<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, code: jint, pressed: jboolean) {
    input(s, InputEvent::Button { code: code as u32, pressed: pressed != 0 });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_scroll<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, dx: jfloat, dy: jfloat) {
    input(s, InputEvent::Scroll { dx, dy });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_key<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, code: jint, pressed: jboolean) {
    input(s, InputEvent::Key { code: code as u32, pressed: pressed != 0 });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_text<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, s: jlong, text: JString<'l>) {
    let text = string(&mut env, &text);
    if !text.is_empty() {
        input(s, InputEvent::Text { text });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_setQuality<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, kbps: jint, fps: jint) {
    if let Some(s) = unsafe { session(s) } {
        s.send(ClientMsg::SetQuality { bitrate_kbps: kbps.max(500) as u32, fps: fps.clamp(10, 120) as u32 });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_requestKeyframe<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong) {
    if let Some(s) = unsafe { session(s) } {
        s.send(ClientMsg::RequestKeyframe);
    }
}

/// A shortcut from the menu, by its number (see event 14). Unknown numbers are ignored.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_shortcut<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, number: jint) {
    if let Some(s) = unsafe { session(s) }
        && let Some(sc) = u8::try_from(number).ok().and_then(homeport_proto::Shortcut::from_number)
    {
        s.shortcut(sc);
    }
}

/// Show another of the PC's screens (an index from event 15).
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_chooseScreen<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, index: jint) {
    if let Some(s) = unsafe { session(s) }
        && index >= 0
    {
        s.choose_screen(index as u32);
    }
}

/// Starts passing the phone's microphone to the PC.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_micStart<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong, sample_rate: jint, channels: jint) {
    if let Some(s) = unsafe { session(s) } {
        s.mic_start(sample_rate.max(8000) as u32, channels.clamp(1, 2) as u8);
    }
}

/// Stops passing the phone's microphone to the PC.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_micStop<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong) {
    if let Some(s) = unsafe { session(s) } {
        s.mic_stop();
    }
}

/// Sends one Opus packet of the phone's microphone to the PC.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_sendMic<'l>(env: JNIEnv<'l>, _: JClass<'l>, s: jlong, packet: JByteArray<'l>) {
    let Some(s) = (unsafe { session(s) }) else { return };
    if let Ok(bytes) = env.convert_byte_array(&packet) {
        s.send_mic(&bytes);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_disconnect<'l>(_: JNIEnv<'l>, _: JClass<'l>, s: jlong) {
    if s != 0 {
        unsafe { Box::from_raw(s as *mut Session) }.disconnect();
    }
}

/// Asks a wake helper to wake a PC (`macs`: comma-separated). Returns the
/// helper's name, or throws with a plain-words reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_wakeVia<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    helper_id: JString<'l>,
    pc_name: JString<'l>,
    macs: JString<'l>,
) -> jstring {
    let (helper_id, pc_name, macs) = (string(&mut env, &helper_id), string(&mut env, &pc_name), string(&mut env, &macs));
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return std::ptr::null_mut();
    };
    match c.wake_via(&helper_id, &pc_name, &crate::wol::parse_mac_list(&macs)) {
        Ok(name) => env.new_string(name).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut()),
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

/// A wake helper's status as lines: "name", "version", "up seconds", "wakes",
/// then "time\ttext" log lines (newest last). Throws if it can't be reached.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_helperStatus<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    helper_id: JString<'l>,
) -> jstring {
    let helper_id = string(&mut env, &helper_id);
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return std::ptr::null_mut();
    };
    match c.helper_status(&helper_id) {
        Ok(s) => {
            let one_line = |t: &str| t.replace(['\n', '\t'], " ");
            let mut out = format!("{}\n{}\n{}\n{}\n", one_line(&s.name), one_line(&s.version), s.up_secs, s.wakes);
            for (t, text) in &s.log {
                out += &format!("{t}\t{}\n", one_line(text));
            }
            env.new_string(out).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
        }
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

/// The PC's quick actions as "id\tlabel" lines (empty: none). Throws with the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_pcActions<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    host_id: JString<'l>,
) -> jstring {
    let host_id = string(&mut env, &host_id);
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return std::ptr::null_mut();
    };
    match c.pc_actions(&host_id) {
        Ok(list) => {
            let one_line = |t: &str| t.replace(['\n', '\t'], " ");
            let out: String = list
                .iter()
                .map(|a| {
                    let state = match a.active {
                        Some(true) => "on",
                        Some(false) => "off",
                        None => "",
                    };
                    format!("{}\t{}\t{}\n", one_line(&a.id), one_line(&a.label), state)
                })
                .collect();
            env.new_string(out)
                .map(|s| s.into_raw())
                .unwrap_or(std::ptr::null_mut())
        }
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

/// Runs one of the PC's quick actions. Returns what happened; throws with the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_runPcAction<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    host_id: JString<'l>,
    action_id: JString<'l>,
) -> jstring {
    let host_id = string(&mut env, &host_id);
    let action_id = string(&mut env, &action_id);
    let Some(c) = (unsafe { client(h) }) else {
        throw(&mut env, "not started");
        return std::ptr::null_mut();
    };
    match c.run_pc_action(&host_id, &action_id) {
        Ok(text) => env
            .new_string(text)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            std::ptr::null_mut()
        }
    }
}

/// Whether the PC answers within `timeout_ms`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_reachable<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    host_id: JString<'l>,
    timeout_ms: jint,
) -> jboolean {
    let host_id = string(&mut env, &host_id);
    match unsafe { client(h) } {
        Some(c) => c.reachable(&host_id, Duration::from_millis(timeout_ms.max(100) as u64)) as jboolean,
        None => 0,
    }
}

/// The phone's network changed (wifi to mobile data and back): tell the
/// endpoint so live and future connections find the best path again at once.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_networkChanged<'l>(_: JNIEnv<'l>, _: JClass<'l>, h: jlong) {
    if let Some(c) = unsafe { client(h) } {
        c.network_change();
    }
}

/// Sends wake packets on the network this phone is on (`macs` and
/// `broadcasts`: comma-separated). Returns packets sent (0 if none could be).
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_Core_wakeLocal<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    macs: JString<'l>,
    broadcasts: JString<'l>,
) -> jint {
    let (macs, broadcasts) = (string(&mut env, &macs), string(&mut env, &broadcasts));
    crate::wol::send_wake(&crate::wol::parse_mac_list(&macs), &crate::wol::parse_ipv4_list(&broadcasts))
        .map(|n| n as jint)
        .unwrap_or(0)
}
