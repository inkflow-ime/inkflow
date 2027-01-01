// SPDX-License-Identifier: GPL-3.0-or-later
// The installer selects the local input framework. Never send a caption or URL.
const service = "org.fcitx.Fcitx5";
let serial = 0;
function publishFocus() {
    const win = workspace.activeWindow;
    const name = win ? win.resourceClass : "";
    const app = /^[A-Za-z0-9._-]{1,128}$/.test(name) ? name.toLowerCase() : "";
    callDBus(service, "/org/fcitx/Fcitx5/InkFlow", "org.gnome.Shell.Extensions.InkFlow",
             "KWinFocus", win ? String(++serial) : "", app);
}
workspace.windowActivated.connect(publishFocus);
publishFocus();
