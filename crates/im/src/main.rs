//! `homeport-im`: a Wayland input method that never types and never shows anything.
//! KDE starts it (when chosen as the virtual keyboard) and tells it when a text box
//! gets or loses keyboard focus; it passes that on to the running Homeport, which
//! tells the phone. See `homeport textfocus`.

use anyhow::{Context, Result};
use homeport_control::{Reply, Request};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};

#[allow(non_upper_case_globals, non_camel_case_types, unused, clippy::all)]
mod proto {
    #[allow(clippy::single_component_path_imports)]
    use wayland_client;
    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/input-method-unstable-v1.xml");
    }
    use self::__interfaces::*;
    use wayland_client::protocol::*;
    wayland_scanner::generate_client_code!("protocols/input-method-unstable-v1.xml");
}
use proto::{zwp_input_method_context_v1::ZwpInputMethodContextV1, zwp_input_method_v1::{self, ZwpInputMethodV1}};

/// The text box KDE last said has focus (given back to KDE when it loses focus).
#[derive(Default)]
struct State {
    context: Option<ZwpInputMethodContextV1>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(_: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = ev
            && interface == "zwp_input_method_v1"
        {
            reg.bind::<ZwpInputMethodV1, _, _>(name, version.min(1), qh, ());
        }
    }
}

impl Dispatch<ZwpInputMethodV1, ()> for State {
    fn event(state: &mut Self, _: &ZwpInputMethodV1, ev: zwp_input_method_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            zwp_input_method_v1::Event::Activate { id } => {
                if let Some(old) = state.context.replace(id) {
                    old.destroy();
                }
                report(true)
            }
            zwp_input_method_v1::Event::Deactivate { .. } => {
                // Each focus gets its own object from KDE; give it back so they don't pile up.
                if let Some(old) = state.context.take() {
                    old.destroy();
                }
                report(false)
            }
        }
    }
    event_created_child!(State, ZwpInputMethodV1, [
        zwp_input_method_v1::EVT_ACTIVATE_OPCODE => (ZwpInputMethodContextV1, ()),
    ]);
}

impl Dispatch<ZwpInputMethodContextV1, ()> for State {
    // Text is never touched: the phone types through the remote desktop, not through here.
    fn event(_: &mut Self, _: &ZwpInputMethodContextV1, _: proto::zwp_input_method_context_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

/// Tells the running Homeport. Silent if it isn't running (nothing to tell).
fn report(active: bool) {
    eprintln!("homeport-im: text focus {}", if active { "on" } else { "off" });
    match homeport_control::call(&Request::TextFocus { active }) {
        Ok(Reply::Error { message }) => eprintln!("homeport-im: Homeport said: {message}"),
        Ok(_) => {}
        Err(e) => eprintln!("homeport-im: {e:#}"),
    }
}

fn main() -> Result<()> {
    let conn = Connection::connect_to_env().context("no Wayland connection")?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut state = State::default();
    // Runs until KDE closes the connection (the setting was changed, or the session ends).
    let result = loop {
        if let Err(e) = queue.blocking_dispatch(&mut state) {
            break Err(e);
        }
    };
    report(false);
    Ok(result?)
}
