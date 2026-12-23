//! The window a meeting shares: black, the size of the monitor, and
//! nothing in it of Kagaz's own. GNOME's extension keeps it out of sight
//! and draws the copy into it. If the extension stops, black is all that
//! is left to share.
//!
//! Spoken to the compositor directly rather than through GTK. Its picture
//! goes through a viewport, which makes GNOME draw the window for every
//! share; a plain window's own pixels are handed over as they are, without
//! what the extension drew over them. And it is always the size asked for,
//! has a picture from the moment it is there (GNOME crashes when a window
//! without one is shared), and takes no clicks.

use std::io::Write;
use std::os::fd::{AsFd, FromRawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer, wl_callback, wl_compositor, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

/// The open window; dropping it closes it.
pub struct Canvas {
    conn: Connection,
    queue: QueueHandle<State>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct State {
    drawn: bool,
    stop: Arc<AtomicBool>,
    surface: wl_surface::WlSurface,
    buffer: wl_buffer::WlBuffer,
}

impl Canvas {
    /// `width` x `height` as the desktop counts, `scale` how many of the
    /// monitor's pixels to one of those (rounded up). Returns once the
    /// window has its picture.
    pub fn open(app_id: &str, title: &str, width: u32, height: u32, scale: u32) -> Result<Canvas, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland desktop: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let (globals, mut events) =
            registry_queue_init::<Start>(&conn).map_err(|e| format!("the desktop did not answer: {e}"))?;
        let _ = events.roundtrip(&mut Start);
        let mut events = conn.new_event_queue::<State>();
        let q = events.handle();
        let missing = |e: wayland_client::globals::BindError| format!("the desktop lacks something the window needs: {e}");
        let compositor: wl_compositor::WlCompositor = globals.bind(&q, 1..=4, ()).map_err(missing)?;
        let shm: wl_shm::WlShm = globals.bind(&q, 1..=1, ()).map_err(missing)?;
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&q, 1..=2, ()).map_err(missing)?;
        let viewporter: wp_viewporter::WpViewporter = globals.bind(&q, 1..=1, ()).map_err(missing)?;

        let (pw, ph) = ((width * scale) as i32, (height * scale) as i32);
        let size = pw * ph * 4;
        let file = memory(size as u64)?;
        let pool = shm.create_pool(file.as_fd(), size, &q, ());
        let buffer = pool.create_buffer(0, pw, ph, pw * 4, wl_shm::Format::Xrgb8888, &q, ());
        pool.destroy();

        let surface = compositor.create_surface(&q, ());
        viewporter.get_viewport(&surface, &q, ()).set_destination(width as i32, height as i32);
        // No clicks: they go to what is under it.
        let nowhere = compositor.create_region(&q, ());
        surface.set_input_region(Some(&nowhere));
        nowhere.destroy();
        let window = shell.get_xdg_surface(&surface, &q, ());
        let top = window.get_toplevel(&q, ());
        top.set_title(title.into());
        top.set_app_id(app_id.into());
        surface.commit();

        let mut state = State { drawn: false, stop: stop.clone(), surface, buffer };
        let (ready, is_ready) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("kagaz-private".into())
            .spawn(move || {
                let mut said = false;
                while !state.stop.load(Ordering::SeqCst) && events.blocking_dispatch(&mut state).is_ok() {
                    if state.drawn && !said {
                        said = true;
                        let _ = ready.send(());
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let canvas = Canvas { conn, queue: q, stop, thread: Some(thread) };
        canvas.conn.flush().map_err(|e| e.to_string())?;
        is_ready
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "the window for the copy did not open".to_string())?;
        Ok(canvas)
    }

    /// Whether the window is still there (the desktop may have gone).
    pub fn open_still(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // An answer wakes the thread, which sees that it is over. The
        // connection closes with it, and the window with that.
        self.conn.display().sync(&self.queue, ());
        let _ = self.conn.flush();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Black pixels in memory the desktop can read.
fn memory(size: u64) -> Result<std::fs::File, String> {
    // SAFETY: a new descriptor, owned by the File from here on.
    let mut f = unsafe {
        let fd = libc::memfd_create(c"kagaz-private".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        std::fs::File::from_raw_fd(fd)
    };
    f.set_len(size).and_then(|_| f.flush()).map_err(|e| e.to_string())?;
    Ok(f)
}

/// Only for the list of what the desktop offers.
struct Start;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Start {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(_: &mut Self, shell: &xdg_wm_base::XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            shell.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(s: &mut Self, window: &xdg_surface::XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = e {
            window.ack_configure(serial);
            s.surface.attach(Some(&s.buffer), 0, 0);
            s.surface.damage(0, 0, i32::MAX, i32::MAX);
            s.surface.commit();
            s.drawn = true;
        }
    }
}

// Asked to close (Alt+F4 with nothing else open, say): it stays; the end
// comes from Kagaz's own switch.
delegate_noop!(State: ignore xdg_toplevel::XdgToplevel);
delegate_noop!(State: ignore wl_callback::WlCallback);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: wl_compositor::WlCompositor);
delegate_noop!(State: wl_region::WlRegion);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: wp_viewporter::WpViewporter);
delegate_noop!(State: wp_viewport::WpViewport);
