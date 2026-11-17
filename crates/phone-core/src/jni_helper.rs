//! Functions the Wake Helper app calls (class `app.homeport.wakehelper.WakeCore`).
//! The handle is a raw pointer to a boxed [`Helper`], passed to Kotlin as `long`.

use crate::helper::Helper;
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jint, jlong, jstring};

fn throw(env: &mut JNIEnv, msg: impl std::fmt::Display) {
    let _ = env.throw_new("java/lang/IllegalStateException", msg.to_string());
}

fn string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

fn jstr(env: &mut JNIEnv, s: impl AsRef<str>) -> jstring {
    env.new_string(s.as_ref()).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Runs `f`; a Rust panic becomes a Java exception (which the app catches)
/// instead of ending the whole app on the TV.
fn guard<'l, T>(env: &mut JNIEnv<'l>, fallback: T, f: impl FnOnce(&mut JNIEnv<'l>) -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut *env))) {
        Ok(v) => v,
        Err(_) => {
            throw(env, "internal error in the wake helper");
            fallback
        }
    }
}

/// # Safety
/// `h` must be 0 or a live handle from `start`.
unsafe fn helper<'a>(h: jlong) -> Option<&'a Helper> {
    unsafe { (h as *const Helper).as_ref() }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_start<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    dir: JString<'l>,
    name: JString<'l>,
    version: JString<'l>,
) -> jlong {
    guard(&mut env, 0, |env| {
        let (dir, name, version) = (string(env, &dir), string(env, &name), string(env, &version));
        match Helper::start(std::path::Path::new(&dir), &name, &version) {
            Ok(h) => Box::into_raw(Box::new(h)) as jlong,
            Err(e) => {
                throw(env, format!("{e:#}"));
                0
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_stop<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong) {
    guard(&mut env, (), |_| {
        if h != 0 {
            drop(unsafe { Box::from_raw(h as *mut Helper) });
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_pairingCode<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        // "QR text\nshort code".
        let code = unsafe { helper(h) }.map(|h| h.pairing_code()).map(|(qr, short)| format!("{qr}\n{short}")).unwrap_or_default();
        jstr(env, code)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_cancelPairing<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong) {
    guard(&mut env, (), |_| {
        if let Some(h) = unsafe { helper(h) } {
            h.cancel_pairing();
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_snapshot<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong) -> jstring {
    guard(&mut env, std::ptr::null_mut(), |env| {
        let s = unsafe { helper(h) }.map(|h| h.snapshot()).unwrap_or_default();
        jstr(env, s)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_changes<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong) -> jlong {
    guard(&mut env, 0, |_| {
        unsafe { helper(h) }.map(|h| h.changes() as jlong).unwrap_or(0)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_note<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong, text: JString<'l>) {
    guard(&mut env, (), |env| {
        let text = string(env, &text);
        if let Some(h) = unsafe { helper(h) } {
            h.note(&text);
        }
    })
}

/// `list`: the home network's broadcast addresses, comma-separated.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_setBroadcasts<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    h: jlong,
    list: JString<'l>,
) {
    guard(&mut env, (), |env| {
        let list = string(env, &list);
        if let Some(h) = unsafe { helper(h) } {
            h.set_broadcasts(crate::wol::parse_ipv4_list(&list));
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_networkChanged<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong) {
    guard(&mut env, (), |_| {
        if let Some(h) = unsafe { helper(h) } {
            h.network_changed();
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_removePhone<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong, id: JString<'l>) {
    guard(&mut env, (), |env| {
        let id = string(env, &id);
        if let Some(h) = unsafe { helper(h) } {
            h.remove_phone(&id);
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_removePc<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong, name: JString<'l>) {
    guard(&mut env, (), |env| {
        let name = string(env, &name);
        if let Some(h) = unsafe { helper(h) } {
            h.remove_pc(&name);
        }
    })
}

/// Wakes a known PC now. Returns packets sent, or throws with the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_homeport_wakehelper_WakeCore_wakeNow<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, h: jlong, name: JString<'l>) -> jint {
    guard(&mut env, 0, |env| {
        let name = string(env, &name);
        let Some(h) = (unsafe { helper(h) }) else { return 0 };
        match h.wake_now(&name) {
            Ok(n) => n as jint,
            Err(e) => {
                throw(env, format!("{e:#}"));
                0
            }
        }
    })
}
