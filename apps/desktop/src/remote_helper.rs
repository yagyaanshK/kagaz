//! A Linux session helper, started explicitly inside the remote desktop.
//! It has no autostart, disk credentials or idle background service.

use gtk::prelude::*;
use gtk::{gdk, glib};
use kagaz_core::remote::helper::{self, Command};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Default)]
struct Drag {
    id: String,
    uris: Vec<String>,
    armed: bool,
    finished: Option<bool>,
    context: Option<gdk::DragContext>,
    failure: Option<String>,
    supplied: bool,
}

#[derive(Default)]
struct Receiving {
    id: String,
    rect: [i32; 4],
    uris: Vec<String>,
    asked: bool,
}

/// Must run on the process's original main thread, before Tauri starts.
pub fn run(token: String) -> Result<(), String> {
    if !helper::valid_token(&token) {
        return Err("Invalid session helper request".into());
    }
    gtk::init().map_err(|_| "The session helper needs a graphical Ubuntu session")?;
    let listener = helper::Listener::bind(token.clone(), ([0u16; 8], helper::PORT).into())
        .or_else(|_| helper::Listener::bind(token, ([0, 0, 0, 0], helper::PORT).into()))
        .map_err(|_| "The session helper port is busy or unavailable")?;
    let ready = listener.ready();
    let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
    // Wayland requires a real input serial before an app can own the
    // clipboard. This deliberate click both supplies it and makes the
    // helper's session-only access visible to the person at the desktop.
    let consent = gtk::Window::new(gtk::WindowType::Toplevel);
    consent.set_title("Kagaz file dragging");
    consent.set_default_size(360, 160);
    consent.set_position(gtk::WindowPosition::Center);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_margin_top(20);
    content.set_margin_bottom(20);
    let note = gtk::Label::new(Some(
        "Enable file dragging for this remote session?\nThe helper stops when the session ends.",
    ));
    note.set_line_wrap(true);
    content.pack_start(&note, true, true, 0);
    let enable = gtk::Button::with_label("Enable for this session");
    enable.set_can_default(true);
    content.pack_start(&enable, false, false, 0);
    consent.add(&content);
    consent.set_default(Some(&enable));
    {
        let consent = consent.clone();
        let clipboard = clipboard.clone();
        let notice = ready.clipboard();
        enable.connect_clicked(move |_| {
            clipboard.set_text(&notice);
            let consent = consent.clone();
            glib::timeout_add_local_once(Duration::from_millis(150), move || consent.hide());
        });
    }
    consent.connect_delete_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });
    consent.show_all();
    enable.grab_focus();
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Kagaz session file helper");
    window.set_decorated(false);
    window.set_skip_taskbar_hint(true);
    window.set_skip_pager_hint(true);
    window.set_accept_focus(false);
    window.set_focus_on_map(false);
    window.set_keep_above(true);
    window.set_app_paintable(true);
    if let Some(visual) = gtk::prelude::GtkWindowExt::screen(&window).and_then(|s| s.rgba_visual()) {
        window.set_visual(Some(&visual));
    }
    window.connect_draw(|_, context| {
        context.set_operator(gtk::cairo::Operator::Source);
        context.set_source_rgba(0.0, 0.0, 0.0, 0.001);
        let _ = context.paint();
        glib::Propagation::Stop
    });
    window.add_events(gdk::EventMask::BUTTON_PRESS_MASK | gdk::EventMask::BUTTON_RELEASE_MASK);
    let targets = [gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::OTHER_APP, 0)];
    window.drag_dest_set(gtk::DestDefaults::empty(), &targets, gdk::DragAction::COPY);
    let drag = Rc::new(RefCell::new(Drag::default()));
    let receiving = Rc::new(RefCell::new(Receiving::default()));
    {
        let drag = drag.clone();
        window.connect_button_press_event(move |window, event| {
            if event.button() != 1 || !drag.borrow().armed {
                return glib::Propagation::Proceed;
            }
            let list = gtk::TargetList::new(&[gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::OTHER_APP, 0)]);
            let context = window.drag_begin_with_coordinates(&list, gdk::DragAction::COPY, 1, Some(event), -1, -1);
            let mut state = drag.borrow_mut();
            state.armed = false;
            state.finished = context.is_none().then_some(false);
            state.context = context;
            window.input_shape_combine_region(Some(&gtk::cairo::Region::create()));
            // On Wayland the new input region takes effect with the next
            // surface commit. Without damage the transparent source keeps
            // catching the drag instead of exposing the application below.
            window.queue_draw();
            glib::Propagation::Stop
        });
    }
    {
        let drag = drag.clone();
        window.connect_drag_data_get(move |_, _, selection, _, _| {
            let mut state = drag.borrow_mut();
            let uris: Vec<_> = state.uris.iter().map(String::as_str).collect();
            selection.set_uris(&uris);
            state.supplied = true;
        });
    }
    {
        let drag = drag.clone();
        window.connect_drag_failed(move |_, _, result| {
            drag.borrow_mut().failure = Some(format!("{result:?}"));
            glib::Propagation::Stop
        });
    }
    {
        let drag = drag.clone();
        window.connect_drag_end(move |window, context| {
            let mut state = drag.borrow_mut();
            state.finished = Some(context.selected_action().contains(gdk::DragAction::COPY));
            state.armed = false;
            state.context = None;
            window.hide();
        });
    }
    {
        let receiving = receiving.clone();
        window.connect_drag_motion(move |window, context, x, y, time| {
            let mut state = receiving.borrow_mut();
            let [left, top, width, height] = state.rect;
            if state.id.is_empty() || x < left || x >= left + width || y < top || y >= top + height {
                return false;
            }
            let has_files = context
                .list_targets()
                .iter()
                .any(|a| a.name().as_str() == "text/uri-list");
            if !has_files {
                context.drag_status(gdk::DragAction::empty(), time);
                return false;
            }
            context.drag_status(gdk::DragAction::COPY, time);
            if !state.asked {
                state.asked = true;
                window.drag_get_data(context, &gdk::Atom::intern("text/uri-list"), time);
            }
            true
        });
    }
    {
        let receiving = receiving.clone();
        window.connect_drag_data_received(move |_, _, _, _, data, _, _| {
            let mut state = receiving.borrow_mut();
            if !state.id.is_empty() {
                state.uris = local_uris(data.uris().iter().map(|u| u.as_str()));
            }
        });
    }
    // The viewer cancels the original remote drag before committing a
    // copy. A release alone never copies, moves or deletes files here.
    window.connect_drag_drop(|_, context, _, _, time| {
        context.drag_status(gdk::DragAction::COPY, time);
        true
    });

    let (tx, rx) = mpsc::channel::<(Command, mpsc::SyncSender<Result<Value, String>>)>();
    let worker = tx.clone();
    std::thread::spawn(move || {
        let _ = listener.serve(Duration::from_secs(90), move |command| {
            let (answer, result) = mpsc::sync_channel(1);
            worker
                .send((command, answer))
                .map_err(|_| "The session helper closed".to_string())?;
            result
                .recv_timeout(Duration::from_secs(4))
                .map_err(|_| "The session helper did not answer".to_string())?
        });
    });
    let cleanup_clipboard = clipboard.clone();
    let cleanup_notice = ready.clipboard();
    glib::timeout_add_local(Duration::from_millis(15), move || {
        while let Ok((command, reply)) = rx.try_recv() {
            let result = (|| -> Result<Value, String> {
                match command {
                    Command::Ping => Ok(json!({"ok":true})),
                    Command::Workarea { screen } => {
                        let (_, monitor) = monitor_for_size(screen)?;
                        let area = monitor.geometry();
                        let work = monitor.workarea();
                        let scale = monitor.scale_factor().max(1);
                        Ok(
                            json!({"rect":[(work.x()-area.x())*scale,(work.y()-area.y())*scale,work.width()*scale,work.height()*scale]}),
                        )
                    }
                    Command::PrepareDrag { id, screen } => {
                        *drag.borrow_mut() = Drag {
                            id: id.clone(),
                            ..Default::default()
                        };
                        *receiving.borrow_mut() = Receiving::default();
                        window.input_shape_combine_region(None);
                        // Wayland delivers clipboard offers only to the focused
                        // application. Focus this transparent source during this
                        // explicit drag, then request the selected RDP files.
                        window.set_accept_focus(true);
                        window.set_focus_on_map(true);
                        overlay_for_size(&window, screen)?;
                        window.show_all();
                        window.present();
                        let (drag, clipboard) = (drag.clone(), clipboard.clone());
                        glib::timeout_add_local_once(Duration::from_millis(200), move || {
                            clipboard.request_uris(move |_, uris| {
                                let mut state = drag.borrow_mut();
                                if state.id == id {
                                    state.uris = local_uris(uris.iter().map(|u| u.as_str()));
                                }
                            });
                        });
                        Ok(json!({"preparing":true}))
                    }
                    Command::StartDrag { id, names, .. } => {
                        let mut state = drag.borrow_mut();
                        if state.id != id || state.uris.len() != names.len() || state.uris.is_empty() {
                            Err("Files are not ready".into())
                        } else {
                            state.armed = true;
                            window.show_all();
                            window.input_shape_combine_region(None);
                            Ok(json!({"ready":true}))
                        }
                    }
                    Command::DragStatus { id } => {
                        let state = drag.borrow();
                        if state.id != id {
                            Err("Unknown drag".into())
                        } else {
                            Ok(
                                json!({"count":state.uris.len(),"armed":state.armed,"done":state.finished.is_some(),"effect":if state.finished==Some(true){1}else{0},"failure":state.failure,"supplied":state.supplied}),
                            )
                        }
                    }
                    Command::CancelDrag { id } => {
                        if drag.borrow().id == id {
                            let context = drag.borrow().context.clone();
                            if let Some(context) = context {
                                context.drag_cancel();
                            }
                            *drag.borrow_mut() = Drag::default();
                            window.hide();
                        }
                        Ok(json!({}))
                    }
                    Command::Receive { id, rect, screen } => {
                        window.set_accept_focus(true);
                        window.set_focus_on_map(true);
                        let origin = overlay_for_size(&window, screen)?;
                        window.show_all();
                        let scale = window.scale_factor().max(1);
                        let rect = [
                            rect[0] / scale - origin[0],
                            rect[1] / scale - origin[1],
                            (rect[2] / scale).max(1),
                            (rect[3] / scale).max(1),
                        ];
                        if rect[0] < 0 || rect[1] < 0 {
                            return Err("The receive target must be below the remote system panel".into());
                        }
                        *receiving.borrow_mut() = Receiving {
                            id,
                            rect,
                            ..Default::default()
                        };
                        let [x, y, w, h] = rect;
                        let region = gtk::cairo::Region::create_rectangle(&gtk::cairo::RectangleInt::new(x, y, w, h));
                        window.input_shape_combine_region(Some(&region));
                        window.queue_draw();
                        Ok(json!({"ready":true}))
                    }
                    Command::ReceiveStatus { id } => {
                        let state = receiving.borrow();
                        if state.id != id {
                            Err("Unknown receive".into())
                        } else {
                            Ok(json!({"count":state.uris.len()}))
                        }
                    }
                    Command::ReceiveCommit { id } => {
                        let state = receiving.borrow();
                        if state.id != id || state.uris.is_empty() {
                            Err("No files received".into())
                        } else {
                            set_files(&clipboard, state.uris.clone());
                            window.hide();
                            Ok(json!({"count":state.uris.len()}))
                        }
                    }
                    Command::ReceiveCancel { id } => {
                        if receiving.borrow().id == id {
                            *receiving.borrow_mut() = Receiving::default();
                            window.hide();
                        }
                        Ok(json!({}))
                    }
                    Command::Close => {
                        window.hide();
                        consent.hide();
                        gtk::main_quit();
                        Ok(json!({}))
                    }
                }
            })();
            let _ = reply.send(result);
        }
        glib::ControlFlow::Continue
    });
    gtk::main();
    if cleanup_clipboard.wait_for_text().as_deref() == Some(cleanup_notice.as_str()) {
        cleanup_clipboard.clear();
    }
    Ok(())
}

fn local_uris<'a>(uris: impl Iterator<Item = &'a str>) -> Vec<String> {
    let uris: Vec<_> = uris.take(257).map(str::to_owned).collect();
    if uris.len() > 256
        || uris
            .iter()
            .any(|uri| glib::filename_from_uri(uri).ok().is_none_or(|(_, host)| host.is_some()))
    {
        return Vec::new();
    }
    uris
}

fn overlay_for_size(window: &gtk::Window, size: [u16; 2]) -> Result<[i32; 2], String> {
    let screen = gtk::prelude::GtkWindowExt::screen(window).ok_or("The graphical session closed")?;
    let (index, monitor) = monitor_for_size(size)?;
    // Fullscreen is used only to place the window on the selected monitor.
    // GNOME puts a fullscreen window above a black backdrop, including for
    // input hit testing. A maximized transparent window lets native drags
    // reach the actual application beneath it.
    let placed = window
        .window()
        .and_then(|surface| gdk::Display::default()?.monitor_at_window(&surface));
    if placed.as_ref() == Some(&monitor) {
        window.unfullscreen();
        window.maximize();
    } else {
        window.fullscreen_on_monitor(&screen, index);
        let overlay = window.clone();
        glib::timeout_add_local_once(Duration::from_millis(120), move || {
            overlay.unfullscreen();
            overlay.maximize();
            overlay.queue_draw();
        });
    }
    let area = monitor.geometry();
    let work = monitor.workarea();
    Ok([work.x() - area.x(), work.y() - area.y()])
}

fn monitor_for_size(size: [u16; 2]) -> Result<(i32, gdk::Monitor), String> {
    let display = gdk::Display::default().ok_or("The graphical session closed")?;
    let mut matches = Vec::new();
    for index in 0..display.n_monitors() {
        let Some(monitor) = display.monitor(index) else {
            continue;
        };
        let area = monitor.geometry();
        let scale = monitor.scale_factor().max(1);
        if (area.width() * scale, area.height() * scale) == (i32::from(size[0]), i32::from(size[1])) {
            matches.push((index, Some(&monitor) == display.primary_monitor().as_ref()));
        }
    }
    let index = if matches.len() == 1 {
        matches[0].0
    } else {
        matches
            .iter()
            .find(|(_, primary)| *primary)
            .map(|(index, _)| *index)
            .ok_or("The shared monitor could not be identified. Reconnect with one screen and try again.")?
    };
    let monitor = display.monitor(index).ok_or("The shared monitor disappeared")?;
    Ok((index, monitor))
}

fn set_files(clipboard: &gtk::Clipboard, uris: Vec<String>) {
    let targets = [
        gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::empty(), 0),
        gtk::TargetEntry::new("x-special/gnome-copied-files", gtk::TargetFlags::empty(), 1),
    ];
    clipboard.set_with_data(&targets, move |_, data, format| {
        if format == 0 {
            data.set_uris(&uris.iter().map(String::as_str).collect::<Vec<_>>());
        } else {
            data.set(
                &gdk::Atom::intern("x-special/gnome-copied-files"),
                8,
                format!("copy\n{}", uris.join("\n")).as_bytes(),
            );
        }
    });
}
