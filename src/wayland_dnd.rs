//! Files dropped on the window under Wayland. winit (0.30) only reports file drops on X11, so on
//! Wayland this listens for them itself: it joins the window's own Wayland connection with a
//! second event queue, asks for a data device for each seat, and accepts drags that carry
//! `text/uri-list` (what file managers offer). A background thread dispatches the queue, so drops
//! arrive even while the app is idle; each one wakes the UI.
//!
//! libwayland lets several threads read one connection: whichever thread reads routes each event
//! to the queue it belongs to, so this doesn't take anything from winit.
//!
//! Compositors may send a drag to only one data device per client: Hyprland sends it to the
//! first one made. egui's clipboard (smithay-clipboard) makes its own on the same connection when
//! the window opens, and ignores drags. So this starts on winit's event loop before there is a
//! window, and `start` returns only once its data devices exist.
//!
//! The connection is winit's event loop's, and closes when that is dropped. The thread must be
//! done with it by then, so it waits for events with a timeout and checks whether to stop, and
//! dropping `Dnd` stops it and waits for it: `main` drops it before the event loop.

use std::collections::HashMap;
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};

pub enum DndEvent {
    /// A drag with files is over the window (true) or has left it (false).
    Hover(bool),
    Drop(Vec<PathBuf>),
}

const URI_LIST: &str = "text/uri-list";

/// The listener's thread, which stops when this is dropped.
pub struct Dnd {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// The listener's events, for the app.
pub struct DndEvents {
    pub rx: Receiver<DndEvent>,
    ctx: Arc<OnceLock<egui::Context>>,
}

impl DndEvents {
    /// Lets events wake the UI. (The listener starts before there is a UI.)
    pub fn attach(&self, ctx: &egui::Context) {
        let _ = self.ctx.set(ctx.clone());
    }
}

impl Drop for Dnd {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct State {
    conn: Connection,
    tx: Sender<DndEvent>,
    ctx: Arc<OnceLock<egui::Context>>,
    manager: Option<WlDataDeviceManager>,
    /// Each seat by its global name, with its data device once there is a manager.
    seats: Vec<(u32, WlSeat, Option<WlDataDevice>)>,
    /// Mime types each live offer has announced.
    mimes: HashMap<wayland_client::backend::ObjectId, Vec<String>>,
    /// The offer of the drag over the window, when it carries files.
    current: Option<WlDataOffer>,
}

impl State {
    fn send(&self, e: DndEvent) {
        let _ = self.tx.send(e);
        if let Some(ctx) = self.ctx.get() {
            ctx.request_repaint();
        }
    }

    fn make_devices(&mut self, qh: &QueueHandle<State>) {
        let Some(m) = &self.manager else { return };
        for (_, seat, device) in &mut self.seats {
            if device.is_none() {
                *device = Some(m.get_data_device(seat, qh, ()));
            }
        }
    }

    /// A seat went away (a device unplugged, a remote session ended): its data device and the
    /// seat itself are released, so they don't linger on the connection.
    fn remove_seat(&mut self, name: u32) {
        let Some(i) = self.seats.iter().position(|(n, ..)| *n == name) else { return };
        let (_, seat, device) = self.seats.remove(i);
        if let Some(d) = device
            && d.version() >= 2
        {
            d.release();
        }
        if seat.version() >= 5 {
            seat.release();
        }
    }

    fn forget(&mut self, offer: &WlDataOffer) {
        self.mimes.remove(&offer.id());
        offer.destroy();
    }

    /// Reads the dropped files' list from the drag source through a pipe.
    fn receive(&mut self, offer: &WlDataOffer) -> Option<Vec<PathBuf>> {
        let (mut reader, writer) = std::io::pipe().ok()?;
        offer.receive(URI_LIST.into(), writer.as_fd());
        drop(writer);
        self.conn.flush().ok()?;
        // The source writes after it hears about the request; don't wait forever on one that
        // never does, or this thread would stop serving drops.
        let (done_tx, done_rx) = channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = reader.read_to_string(&mut text);
            let _ = done_tx.send(text);
        });
        let text = done_rx.recv_timeout(Duration::from_secs(3)).ok()?;
        crate::app::file_uris(&text)
    }
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(state: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_registry::Event::Global { name, interface, version } => {
                match interface.as_str() {
                    "wl_seat" => state.seats.push((name, registry.bind::<WlSeat, _, _>(name, version.min(5), qh, ()), None)),
                    "wl_data_device_manager" => state.manager = Some(registry.bind::<WlDataDeviceManager, _, _>(name, version.min(3), qh, ())),
                    _ => {}
                }
                state.make_devices(qh);
            }
            wl_registry::Event::GlobalRemove { name } => state.remove_seat(name),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: wayland_client::protocol::wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: wayland_client::protocol::wl_data_device_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(state: &mut Self, offer: &WlDataOffer, event: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            state.mimes.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(state: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_device::Event::Enter { serial, id: Some(offer), .. } => {
                if let Some(old) = state.current.take() {
                    state.forget(&old);
                }
                let has_files = state.mimes.get(&offer.id()).is_some_and(|m| m.iter().any(|t| t == URI_LIST));
                if has_files {
                    offer.accept(serial, Some(URI_LIST.into()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy, DndAction::Copy);
                    }
                    state.current = Some(offer);
                    state.send(DndEvent::Hover(true));
                } else {
                    offer.accept(serial, None);
                    state.forget(&offer);
                }
            }
            wl_data_device::Event::Leave => {
                if let Some(offer) = state.current.take() {
                    state.forget(&offer);
                    state.send(DndEvent::Hover(false));
                }
            }
            wl_data_device::Event::Drop => {
                if let Some(offer) = state.current.take() {
                    let files = state.receive(&offer);
                    if offer.version() >= 3 {
                        offer.finish();
                    }
                    state.forget(&offer);
                    state.send(DndEvent::Hover(false));
                    if let Some(files) = files {
                        state.send(DndEvent::Drop(files));
                    }
                }
            }
            // Clipboard offers also come to every data device; the app reads the clipboard elsewhere.
            wl_data_device::Event::Selection { id: Some(offer) } => state.forget(&offer),
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

/// Starts listening on the event loop's Wayland connection, and waits until its data devices
/// exist, so they come before the clipboard's. None when the app isn't on Wayland.
///
/// The returned `Dnd` must be dropped before `display` closes its connection.
pub fn start(display: &impl raw_window_handle::HasDisplayHandle) -> Option<(Dnd, DndEvents)> {
    use raw_window_handle::RawDisplayHandle;
    let RawDisplayHandle::Wayland(h) = display.display_handle().ok()?.as_raw() else { return None };
    // SAFETY: the display is the event loop's; the caller drops `Dnd`, which stops every use of
    // it, before the event loop.
    let backend = unsafe { wayland_client::backend::Backend::from_foreign_display(h.display.as_ptr().cast()) };
    let (dnd, events, ready) = start_on(Connection::from_backend(backend))?;
    // Without a reply the devices may come late (after the clipboard's); drops then may not
    // arrive, but nothing else is affected.
    let _ = ready.recv_timeout(Duration::from_secs(2));
    Some((dnd, events))
}

/// Listens on `conn`; also returns how many data devices were set up once the first round trips
/// are done.
fn start_on(conn: Connection) -> Option<(Dnd, DndEvents, Receiver<usize>)> {
    let mut queue: EventQueue<State> = conn.new_event_queue();
    let ctx = Arc::new(OnceLock::new());
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let (tx, rx) = channel();
    let mut state = State { conn: conn.clone(), tx, ctx: ctx.clone(), manager: None, seats: vec![], mimes: HashMap::new(), current: None };
    let (ready_tx, ready_rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let thread = std::thread::Builder::new()
        .name("wayland-dnd".into())
        .spawn(move || {
            // Two round trips: globals arrive in the first, the devices are made in reply.
            for _ in 0..2 {
                if queue.roundtrip(&mut state).is_err() {
                    return;
                }
            }
            let _ = ready_tx.send(state.seats.iter().filter(|(.., d)| d.is_some()).count());
            while !stopping.load(Ordering::Relaxed) {
                if dispatch_for(&mut queue, &mut state, 100).is_err() {
                    return;
                }
            }
        })
        .ok()?;
    Some((Dnd { stop, thread: Some(thread) }, DndEvents { rx, ctx }, ready_rx))
}

/// Dispatches the events that arrive within `ms` milliseconds: `blocking_dispatch` with a
/// timeout, so the thread can notice it should stop.
fn dispatch_for(queue: &mut EventQueue<State>, state: &mut State, ms: i32) -> Result<(), wayland_client::DispatchError> {
    use std::os::fd::AsRawFd;
    queue.dispatch_pending(state)?;
    queue.flush()?;
    // None: events are already queued, to be dispatched first.
    if let Some(guard) = queue.prepare_read() {
        let mut pfd = libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, for the length given.
        let ready = unsafe { libc::poll(&mut pfd, 1, ms) };
        if ready > 0 {
            match guard.read() {
                Ok(_) => {}
                // Another thread (winit's) read the events first.
                Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
        // Without events, dropping the guard cancels the read.
    }
    queue.dispatch_pending(state)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the real compositor, as an invisible client (no window): the data devices are set
    /// up without protocol errors, and the thread keeps serving the queue. Needs a Wayland session.
    #[test]
    #[ignore]
    fn binds_data_devices_on_the_session() {
        let Ok(own) = Connection::connect_to_env() else { return };
        // Share the connection the way the app shares the window's: through the raw display.
        let ptr = own.backend().display_ptr();
        let conn = Connection::from_backend(unsafe { wayland_client::backend::Backend::from_foreign_display(ptr) });
        let (dnd, _events, ready) = start_on(conn).unwrap();
        let devices = ready.recv_timeout(Duration::from_secs(5)).expect("round trips finished");
        assert!(devices >= 1, "a data device per seat");
        // Still healthy after a while, with the first owner reading the same connection too.
        for _ in 0..10 {
            own.roundtrip().unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(own.protocol_error().is_none());
        // Dropping it stops the thread promptly, before the connection would be closed.
        let t = std::time::Instant::now();
        drop(dnd);
        assert!(t.elapsed() < Duration::from_millis(500), "stopped in {:?}", t.elapsed());
        println!("data devices: {devices}");
    }
}
