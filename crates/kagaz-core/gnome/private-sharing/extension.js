// Kagaz's private sharing: a live copy of the screen without the apps the
// person chose to hide. Kagaz opens an empty window ("the canvas"); this
// extension keeps it under the wallpaper, where nobody sees it, and draws
// the copy into it, so a meeting (or Kagaz itself, for a TV) that shares
// that window shares the copy. It can also put the copy on another
// monitor (a room's screen on a cable).
//
// The copy is made from what may show, never by taking things out of a
// finished picture: the wallpaper, the top bar and the windows of apps
// that are known and not hidden. A window that cannot be told apart stays
// out. Notifications, the dock, menus of the desktop itself and the
// overview are never in it.
//
// Nothing here runs until Kagaz asks over the session bus, and everything
// ends when Kagaz goes away, asks for the end, or the screen locks.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Background from 'resource:///org/gnome/shell/ui/background.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

// Raised whenever Kagaz must not talk to an older copy of this file that
// GNOME still has loaded (it loads extensions once, at sign-in).
const VERSION = 1;
const NAME = 'app.kagaz.PrivateSharing';
const PATH = '/app/kagaz/PrivateSharing';
const IFACE = `<node><interface name="${NAME}">
  <property name="Version" type="u" access="read"/>
  <method name="Look"><arg type="s" direction="out"/></method>
  <method name="Begin"><arg type="s" direction="in"/><arg type="t" direction="out"/></method>
  <method name="Set"><arg type="s" direction="in"/></method>
  <method name="End"/>
  <signal name="Changed"/>
  <signal name="Ended"><arg type="s"/></signal>
</interface></node>`;

const T = Meta.WindowType;
// Windows that belong to another one, and are shown only with it.
const LOOSE = new Set([T.MENU, T.DROPDOWN_MENU, T.POPUP_MENU, T.TOOLTIP, T.NOTIFICATION, T.COMBO, T.DND, T.OVERRIDE_OTHER]);

function appOf(w) {
    const app = Shell.WindowTracker.get_default().get_window_app(w);
    return app && !app.is_window_backed() ? app : null;
}

const classesOf = w => [w.get_sandboxed_app_id?.(), w.get_gtk_application_id?.(), w.get_wm_class(), w.get_wm_class_instance?.()]
    .filter(c => c).map(c => `class:${c}`);

// What a window's app is known by: its launcher when GNOME knows it, else
// (for the first moments, or for good) the names the window gives. A web
// app's window can carry its browser's name too, so that one does not
// count once the launcher is known.
function namesOf(w) {
    const app = appOf(w);
    return app ? [app.get_id()] : classesOf(w);
}

// The pointer's picture, as the magnifier draws it.
const Pointer = GObject.registerClass({
    Implements: [Clutter.Content],
}, class KagazPointer extends GObject.Object {
    vfunc_get_preferred_size() {
        return this.texture ? [true, this.texture.get_width(), this.texture.get_height()] : [false, 0, 0];
    }

    vfunc_paint_content(actor, node, _context) {
        if (!this.texture)
            return;
        const [min, mag] = actor.get_content_scaling_filters();
        const t = new Clutter.TextureNode(this.texture, null, min, mag);
        node.add_child(t);
        t.add_rectangle(actor.get_content_box());
    }
});

// One copy of a monitor. `hiddenHere`: painted only into a window share,
// never on the person's own screen.
const Copy = GObject.registerClass(
class KagazCopy extends Clutter.Actor {
    _init(sharing, monitor, hiddenHere) {
        super._init({
            width: monitor.width, height: monitor.height,
            clip_to_allocation: true, reactive: false,
        });
        this._sharing = sharing;
        this._monitor = monitor;
        this._hiddenHere = hiddenHere;
        this._shown = new Map(); // window actor -> its stand-in here
        // Its own wallpaper: the screen's own is not drawn where windows
        // cover it, hidden ones too.
        this._wallpaper = new Clutter.Actor({width: monitor.width, height: monitor.height});
        this.add_child(this._wallpaper);
        this._backgrounds = new Background.BackgroundManager({
            container: this._wallpaper, monitorIndex: monitor.index, controlPosition: false,
        });
        this._windows = new Clutter.Actor();
        this.add_child(this._windows);
        this._panel = new Clutter.Clone({source: Main.layoutManager.panelBox});
        this.add_child(this._panel);
        this._pointer = new Clutter.Actor({content: new Pointer(), request_mode: Clutter.RequestMode.CONTENT_SIZE});
        this.add_child(this._pointer);
        this.connect('destroy', () => this._backgrounds?.destroy());
    }

    vfunc_paint(context) {
        if (this._hiddenHere && this._sharing.painting)
            return;
        super.vfunc_paint(context);
    }

    _place(actor, x, y) {
        x -= this._monitor.x;
        y -= this._monitor.y;
        if (actor.x !== x || actor.y !== y)
            actor.set_position(x, y);
    }

    _see(actor, yes) {
        if (actor.visible !== yes)
            actor.visible = yes;
    }

    // Brings the copy up to `plan` ([window actor, 'show' or 'glass']),
    // lowest first. Touches only what changed: a change asks for another
    // frame, and a still screen must stay still.
    sync(plan) {
        const wanted = new Map(plan);
        for (const [actor, s] of this._shown) {
            if (wanted.get(actor) !== s.how) {
                s.stand.destroy();
                this._shown.delete(actor);
            }
        }
        let below = null;
        for (const [actor, how] of plan) {
            let s = this._shown.get(actor);
            if (!s) {
                s = {how, stand: how === 'show' ? new Clutter.Clone({source: actor}) : this._glass()};
                this._shown.set(actor, s);
                this._windows.add_child(s.stand);
            }
            if (how === 'show') {
                this._place(s.stand, actor.x, actor.y);
            } else {
                const r = actor.meta_window.get_frame_rect();
                this._place(s.stand, r.x, r.y);
                if (s.stand.width !== r.width || s.stand.height !== r.height)
                    s.stand.set_size(r.width, r.height);
            }
            if (s.stand.get_previous_sibling() !== below)
                this._windows.set_child_above_sibling(s.stand, below);
            if (below === null && s.stand.get_previous_sibling())
                this._windows.set_child_below_sibling(s.stand, null);
            below = s.stand;
        }
        const panel = Main.layoutManager.panelBox;
        this._place(this._panel, panel.x, panel.y);
        this._see(this._panel, panel.visible);
        this.syncPointer();
    }

    // Glass over what is behind: nothing of the hidden window is in it.
    _glass() {
        const glass = new St.Widget({style: 'background-color: rgba(70, 74, 82, 0.72); border-radius: 12px;'});
        glass.add_effect(new Shell.BlurEffect({mode: Shell.BlurMode.BACKGROUND, radius: 60, brightness: 0.85}));
        return glass;
    }

    syncPointer() {
        const p = this._sharing.pointer;
        const content = this._pointer.content;
        if (content.texture !== p.texture) {
            content.texture = p.texture;
            content.invalidate_size();
            content.invalidate();
        }
        this._see(this._pointer, p.shown);
        if (p.texture) {
            const [w, h] = [p.texture.get_width() / p.scale, p.texture.get_height() / p.scale];
            if (this._pointer.width !== w || this._pointer.height !== h)
                this._pointer.set_size(w, h);
        }
        this._place(this._pointer, p.x, p.y);
    }
});

class Sharing {
    constructor(options, done) {
        this.painting = false;
        this.pointer = {shown: false, texture: null, scale: 1, x: 0, y: 0};
        this._copies = [];
        this._ids = [];
        this._done = done;
        this._pid = options.pid;
        this._title = options.title;
        this._focus = global.display.focus_window;
        this.set(options);
        this._listen(global.stage, 'before-paint', () => { this.painting = true; });
        this._listen(global.stage, 'after-paint', () => { this.painting = false; });
        this._listen(global.stage, 'before-update', () => this._update());
        this._listen(Main.layoutManager, 'monitors-changed', () => done('The screens changed.'));
        this._tracker = global.backend.get_cursor_tracker?.() ?? Meta.CursorTracker.get_for_display(global.display);
        this._tracker.track_position?.();
        this._listen(this._tracker, 'position-invalidated', () => this._pointerMoved());
        this._listen(this._tracker, 'cursor-changed', () => this._pointerMoved());
    }

    _listen(object, signal, f) {
        this._ids.push([object, object.connect(signal, f)]);
    }

    set(options) {
        this._hidden = new Set(options.hidden ?? []);
        this._look = options.look === 'glass' ? 'glass' : 'gone';
        this._monitor = Main.layoutManager.monitors[options.monitor ?? Main.layoutManager.primaryIndex] ?? Main.layoutManager.primaryMonitor;
        const wanted = options.second ?? -1;
        if ((this._second?.index ?? -1) !== wanted) {
            this._dropSecond();
            const m = Main.layoutManager.monitors[wanted];
            if (m && m !== this._monitor)
                this._showOn(m);
        }
        if (this._canvas)
            this._update();
    }

    // The copy over another monitor, as large as fits.
    _showOn(m) {
        const box = new St.Widget({
            x: m.x, y: m.y, width: m.width, height: m.height, reactive: false, style: 'background-color: black;',
        });
        const copy = new Copy(this, this._monitor, false);
        const s = Math.min(m.width / this._monitor.width, m.height / this._monitor.height);
        copy.set_scale(s, s);
        copy.set_position((m.width - this._monitor.width * s) / 2, (m.height - this._monitor.height * s) / 2);
        box.add_child(copy);
        Main.layoutManager.addTopChrome(box);
        this._second = {index: m.index, box, copy};
        this._copies.push(copy);
    }

    _dropSecond() {
        const s = this._second;
        this._second = null;
        if (!s)
            return;
        this._copies = this._copies.filter(c => c !== s.copy);
        Main.layoutManager.removeChrome(s.box);
        s.box.destroy();
    }

    // Kagaz's empty window, once it is there: under the wallpaper, on
    // every workspace, in no list of windows.
    canvas() {
        const known = () => {
            for (const a of global.get_window_actors()) {
                const w = a.meta_window;
                if (w.get_pid() === this._pid && w.get_title() === this._title)
                    return a;
            }
            return null;
        };
        return new Promise((resolve, reject) => {
            let left = 250;
            const look = () => {
                const a = this._gone ? null : known();
                if (a) {
                    this._take(a);
                    const r = a.meta_window.get_buffer_rect();
                    // GNOME crashes when a window with no picture yet is
                    // shared, so one is waited for.
                    if (r.width === this._monitor.width && r.height === this._monitor.height) {
                        resolve(a.meta_window.get_id());
                        this._wait = 0;
                        return GLib.SOURCE_REMOVE;
                    }
                }
                if (this._gone || --left <= 0) {
                    this._wait = 0;
                    reject(new Error('Kagaz\'s window for the copy did not open.'));
                    return GLib.SOURCE_REMOVE;
                }
                return GLib.SOURCE_CONTINUE;
            };
            this._wait = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 20, look);
        });
    }

    _take(actor) {
        const w = actor.meta_window;
        const m = this._monitor;
        if (this._canvas !== actor) {
            this._canvas = actor;
            w.hide_from_window_list?.();
            w.stick();
            this._listen(actor, 'destroy', () => {
                this._canvas = null;
                this._copy = null;
                this._done('Kagaz closed its window for the copy.');
            });
            this._listen(w, 'notify::minimized', () => w.minimized && w.unminimize());
            // Never the window the person types into.
            this._listen(global.display, 'notify::focus-window', () => {
                const f = global.display.focus_window;
                if (f && f !== w)
                    this._focus = f;
                else if (f === w)
                    this._refocus();
            });
            if (global.display.focus_window === w)
                this._refocus();
            this._copy = new Copy(this, m, true);
            actor.add_child(this._copy);
            this._copies.push(this._copy);
        }
        this._update();
    }

    _refocus() {
        const others = global.get_window_actors().map(a => a.meta_window)
            .filter(w => w && w !== this._canvas?.meta_window && !w.minimized && !w.skip_taskbar && w.showing_on_its_workspace());
        const to = others.includes(this._focus) ? this._focus : others.pop();
        if (to)
            to.activate(global.get_current_time());
        else
            global.display.unset_input_focus(global.get_current_time());
    }

    // The copy above the window's own black. Kagaz makes the window the
    // monitor's size and gives it a picture before it is seen.
    _hold() {
        if (this._canvas.get_last_child() !== this._copy)
            this._canvas.set_child_above_sibling(this._copy, null);
    }

    // What may be seen of a window: 'show', 'glass' or null.
    _fate(w) {
        if (w === this._canvas?.meta_window)
            return null;
        const chain = [];
        for (let x = w; x && chain.length < 16; x = x.get_transient_for())
            chain.push(x);
        if (chain.some(x => namesOf(x).some(n => this._hidden.has(n))))
            return LOOSE.has(w.get_window_type()) ? null : this._look === 'glass' ? 'glass' : null;
        const root = chain[chain.length - 1];
        if (LOOSE.has(root.get_window_type()) || root.is_override_redirect()) {
            // A menu that does not say whose it is: out, when its program
            // also has a hidden window.
            const pid = root.get_pid();
            if (pid <= 0 || this._hiddenPids.has(pid))
                return null;
            return 'show';
        }
        // Not known yet (or ever): out.
        return namesOf(root).length ? 'show' : null;
    }

    plan() {
        const actors = global.get_window_actors();
        this._hiddenPids = new Set();
        for (const a of actors) {
            const w = a.meta_window;
            if (w && namesOf(w).some(n => this._hidden.has(n)))
                this._hiddenPids.add(w.get_pid());
        }
        const plan = [];
        for (const a of actors) {
            const w = a.meta_window;
            if (!w || !a.visible || w.minimized || a.is_destroyed?.())
                continue;
            const fate = this._fate(w);
            if (fate)
                plan.push([a, fate]);
        }
        return plan;
    }

    _pointerNow() {
        const p = this.pointer;
        const [x, y] = global.get_pointer();
        const [hotX, hotY] = this._tracker.get_hot();
        p.texture = this._tracker.get_sprite();
        // The sprite may be drawn larger than it shows; as the magnifier,
        // told from the size the person set.
        p.scale = p.texture
            ? Math.max(1, Math.floor((p.texture.get_width() + p.texture.get_height()) / 2 / Meta.prefs_get_cursor_size() + 0.1)) : 1;
        p.x = x - hotX / p.scale;
        p.y = y - hotY / p.scale;
        p.shown = this._tracker.get_pointer_visible() && !!p.texture && !this._overHidden(x, y);
    }

    // Over a hidden window the pointer is not shown either.
    _overHidden(x, y) {
        const actors = global.get_window_actors();
        for (let i = actors.length - 1; i >= 0; i--) {
            const w = actors[i].meta_window;
            if (!w || !actors[i].visible || w.minimized || w === this._canvas?.meta_window)
                continue;
            const r = w.get_frame_rect();
            if (x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)
                return this._fate(w) !== 'show';
        }
        return false;
    }

    _pointerMoved() {
        if (!this._copies.length)
            return;
        this._pointerNow();
        for (const c of this._copies)
            c.syncPointer();
        this._canvas?.emit('damaged');
    }

    _update() {
        if (!this._copies.length)
            return;
        const plan = this.plan();
        this._pointerNow();
        for (const c of this._copies)
            c.sync(plan);
        if (this._canvas) {
            this._hold();
            const group = this._canvas.get_parent();
            if (group && group.get_first_child() !== this._canvas)
                group.set_child_below_sibling(this._canvas, null);
            // The share takes a new picture. Said before GNOME readies its
            // own frame: later, a share that shows the pointer drops it.
            this._canvas.emit('damaged');
        }
    }

    end() {
        this._gone = true;
        if (this._wait)
            GLib.source_remove(this._wait);
        this._wait = 0;
        for (const [o, id] of this._ids) {
            try {
                o.disconnect(id);
            } catch {
                // already gone with its window
            }
        }
        this._ids = [];
        this._tracker.untrack_position?.();
        this._dropSecond();
        for (const c of this._copies)
            c.destroy();
        this._copies = [];
        this._copy = null;
        this._canvas = null;
    }
}

export default class PrivateSharing extends Extension {
    enable() {
        this._sharing = null;
        this._object = Gio.DBusExportedObject.wrapJSObject(IFACE, this);
        this._object.export(Gio.DBus.session, PATH);
        this._name = Gio.bus_own_name(Gio.BusType.SESSION, NAME, Gio.BusNameOwnerFlags.NONE, null, null, null);
        this._apps = Shell.AppSystem.get_default().connect('app-state-changed', () => this._object.emit_signal('Changed', null));
    }

    // Also when the screen locks: the copy ends there.
    disable() {
        this._stop('The screen was locked.');
        Shell.AppSystem.get_default().disconnect(this._apps);
        Gio.bus_unown_name(this._name);
        this._object.unexport();
        this._object = null;
    }

    get Version() {
        return VERSION;
    }

    // The apps open now, and the monitors.
    Look() {
        const apps = new Map();
        for (const a of global.get_window_actors()) {
            const w = a.meta_window;
            if (!w || w.skip_taskbar || w.is_override_redirect() || w.get_transient_for())
                continue;
            const names = namesOf(w);
            if (!names.length)
                continue;
            const app = appOf(w);
            const one = apps.get(names[0]) ?? {
                id: names[0], names: [], windows: 0,
                name: app ? app.get_name() : names[0].slice('class:'.length), icon: app?.get_icon()?.to_string() ?? '',
            };
            one.windows++;
            one.names = [...new Set([...one.names, ...names, ...classesOf(w)])];
            apps.set(names[0], one);
        }
        return JSON.stringify({
            version: VERSION,
            on: !!this._sharing,
            apps: [...apps.values()],
            monitors: Main.layoutManager.monitors.map(m => ({
                index: m.index, width: m.width, height: m.height,
                scale: global.display.get_monitor_scale(m.index), primary: m.index === Main.layoutManager.primaryIndex,
                name: global.backend.get_monitor_manager().get_logical_monitors?.()
                    .find(l => l.get_number?.() === m.index)?.get_monitors?.()[0]?.get_display_name?.() ?? '',
            })),
        });
    }

    BeginAsync([text], invocation) {
        const refuse = why => invocation.return_dbus_error(`${NAME}.Error`, why);
        if (this._sharing)
            return refuse('Private sharing is already on.');
        const caller = invocation.get_sender();
        const options = JSON.parse(text);
        const sharing = new Sharing(options, why => {
            if (this._sharing === sharing)
                this._later(why);
        });
        this._sharing = sharing;
        this._caller = caller;
        this._watch = Gio.bus_watch_name(Gio.BusType.SESSION, caller, Gio.BusNameWatcherFlags.NONE, null,
            () => this._stop('Kagaz closed.'));
        sharing.canvas().then(
            id => invocation.return_value(new GLib.Variant('(t)', [id])),
            e => {
                if (this._sharing === sharing)
                    this._stop(e.message);
                refuse(e.message);
            }).catch(logError);
    }

    SetAsync([text], invocation) {
        if (!this._sharing || invocation.get_sender() !== this._caller)
            return invocation.return_dbus_error(`${NAME}.Error`, 'Private sharing is not on.');
        this._sharing.set(JSON.parse(text));
        invocation.return_value(null);
    }

    EndAsync(_none, invocation) {
        if (this._sharing && invocation.get_sender() === this._caller)
            this._stop('');
        invocation.return_value(null);
    }

    // Out of the signal that found the end: the actors may be in use.
    _later(why) {
        this._idle ??= GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._idle = null;
            this._stop(why);
            return GLib.SOURCE_REMOVE;
        });
    }

    _stop(why) {
        if (this._idle) {
            GLib.source_remove(this._idle);
            this._idle = null;
        }
        if (this._watch)
            Gio.bus_unwatch_name(this._watch);
        this._watch = 0;
        const s = this._sharing;
        this._sharing = null;
        this._caller = null;
        if (s) {
            s.end();
            this._object?.emit_signal('Ended', new GLib.Variant('(s)', [why]));
        }
    }
}
