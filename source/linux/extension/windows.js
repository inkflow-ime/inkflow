// SPDX-License-Identifier: GPL-3.0-or-later
// A separate path from the Fcitx-owned candidate surface. A panel can request
// changes only to its own xdg_toplevel, never by title or arbitrary window id.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

function request(text) {
    if (text.length > 512) throw Error('payload');
    const {position, center, above, skipTaskbar} = JSON.parse(text);
    if (typeof center !== 'boolean' ||
        ![above, skipTaskbar].every(v => v === null || typeof v === 'boolean') ||
        !(position === null || (!center && Array.isArray(position) && position.length === 2 &&
          position.every(v => Number.isInteger(v) && v >= -2147483648 && v <= 2147483647))))
        throw Error('options');
    return {position, center, above, skipTaskbar};
}

function place(win, {position, center, above, skipTaskbar}) {
    if (above !== null && above !== win.is_above())
        above ? win.make_above() : win.unmake_above();
    if (skipTaskbar !== null && win.hide_from_window_list && win.show_in_window_list)
        skipTaskbar ? win.hide_from_window_list() : win.show_in_window_list();
    if (center) {
        const area = win.get_work_area_current_monitor();
        const rect = win.get_frame_rect();
        position = [area.x + Math.round((area.width - rect.width) / 2),
            area.y + Math.round((area.height - rect.height) / 2)];
    }
    if (position && win.allows_move()) win.move_frame(false, ...position);
    const {x, y} = win.get_frame_rect();
    const top = win.is_above();
    const skip = win.is_skip_taskbar();
    const exact = (!position || (position[0] === x && position[1] === y)) &&
        (above === null || top === above) && (skipTaskbar === null || skipTaskbar === skip);
    return {status: exact ? 'applied' : 'constrained', position: [x, y], above: top, skipTaskbar: skip};
}

export class WindowRequests {
    constructor(bus) {
        this.bus = bus;
        this.pending = new Map();
        this.cancel = new Gio.Cancellable();
    }

    configure(sender, args, invocation) {
        const [id, text] = args.deepUnpack();
        const finish = result => invocation.return_value(new GLib.Variant('(s)', [JSON.stringify(result)]));
        const fail = () => finish({status: 'unavailable'});
        let options;
        try {
            if (!/^org\.inkflow\.Panel\.w[0-9]{1,20}$/.test(id)) return fail();
            options = request(text);
        } catch { return fail(); }
        this.bus.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
            'GetConnectionUnixProcessID', new GLib.Variant('(s)', [sender]), new GLib.VariantType('(u)'),
            Gio.DBusCallFlags.NONE, 500, this.cancel, (bus, reply) => {
                let pid;
                try {
                    [pid] = bus.call_finish(reply).deepUnpack();
                    if (!pid || !GLib.file_read_link('/proc/' + pid + '/exe').endsWith('/inkflow-panel'))
                        return fail();
                } catch { return fail(); }
                // The Wayland commit and D-Bus message arrive on independent connections.
                let tries = 0;
                const attempt = () => {
                    try {
                        if (this.cancel.is_cancelled() || Main.sessionMode.isLocked) return fail();
                        const matches = global.get_window_actors().map(a => a.get_meta_window())
                            .filter(w => w && w.get_client_type() === Meta.WindowClientType.WAYLAND &&
                                w.get_pid() === pid && w.get_wm_class() === id);
                        if (!matches.length && ++tries < 30) return GLib.SOURCE_CONTINUE;
                        if (matches.length !== 1) return fail();
                        finish(place(matches[0], options));
                    } catch { fail(); }
                    return GLib.SOURCE_REMOVE;
                };
                if (!attempt()) return;
                const timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 32, () => {
                    if (attempt()) return GLib.SOURCE_CONTINUE;
                    this.pending.delete(timer);
                    return GLib.SOURCE_REMOVE;
                });
                this.pending.set(timer, fail);
            });
    }

    destroy() {
        this.cancel.cancel();
        for (const [id, fail] of this.pending) {
            GLib.Source.remove(id);
            fail();
        }
        this.pending.clear();
    }
}
