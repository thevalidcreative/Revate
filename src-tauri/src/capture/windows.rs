//! Listing open windows, so one can be picked as the recording area.

use serde::Serialize;

use crate::utils::capture_meta::PixelRect;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub app: String,
    /// Global physical pixels, except on macOS where they are logical points.
    pub rect: PixelRect,
}

/// Visible windows, front to back, without Revate's own.
pub fn list() -> Vec<WindowInfo> {
    // Only old X11 apps would show up.
    if super::platform::is_wayland() {
        return Vec::new();
    }
    let own = std::process::id();
    system::windows()
        .into_iter()
        .filter(|(pid, w)| *pid != own && w.rect.width >= 80 && w.rect.height >= 60)
        .map(|(_, window)| window)
        .collect()
}

/// Whether windows can be see-through.
#[cfg(target_os = "linux")]
pub fn is_composited() -> bool {
    system::is_composited()
}

/// The focused window's app and title.
pub fn active() -> Option<(String, String)> {
    if super::platform::is_wayland() {
        return None;
    }
    let (pid, window) = system::active()?;
    (pid != std::process::id()).then_some((window.app, window.title))
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::*;

    fn describe(w: x_win::WindowInfo) -> (u32, WindowInfo) {
        let p = w.position;
        let rect = PixelRect::new(p.x, p.y, p.width.max(0) as u32, p.height.max(0) as u32);
        (w.info.process_id, WindowInfo { id: w.id, title: w.title, app: w.info.name, rect })
    }

    pub fn windows() -> Vec<(u32, WindowInfo)> {
        x_win::get_open_windows().unwrap_or_default().into_iter().map(describe).collect()
    }

    pub fn active() -> Option<(u32, WindowInfo)> {
        x_win::get_active_window().ok().map(describe)
    }
}

/// Straight from the window manager. `x-win` skips every window that does not
/// state its type, though the specification says those are ordinary windows.
#[cfg(target_os = "linux")]
mod system {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
    use x11rb::rust_connection::RustConnection;

    use super::*;

    struct Desktop {
        x: RustConnection,
        root: Window,
    }

    impl Desktop {
        fn open() -> Option<Self> {
            let (x, screen) = x11rb::connect(None).ok()?;
            let root = x.setup().roots[screen].root;
            Some(Self { x, root })
        }

        fn atom(&self, name: &str) -> Option<Atom> {
            Some(self.x.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom)
        }

        fn numbers(&self, window: Window, name: &str) -> Vec<u32> {
            let read = || {
                let atom = self.atom(name)?;
                let reply = self.x.get_property(false, window, atom, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()?;
                let values = reply.value32()?.collect();
                Some(values)
            };
            read().unwrap_or_default()
        }

        fn text(&self, window: Window, atom: Atom) -> Option<String> {
            let reply = self.x.get_property(false, window, atom, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
            (!reply.value.is_empty()).then(|| String::from_utf8_lossy(&reply.value).into_owned())
        }

        fn describe(&self, window: Window) -> Option<(u32, WindowInfo)> {
            let size = self.x.get_geometry(window).ok()?.reply().ok()?;
            let at = self.x.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
            let title = self
                .text(window, self.atom("_NET_WM_NAME")?)
                .or_else(|| self.text(window, AtomEnum::WM_NAME.into()))
                .unwrap_or_default();
            // Two names, each ending in a zero byte; the second is the app's.
            let class = self.text(window, AtomEnum::WM_CLASS.into()).unwrap_or_default();
            let app = class.split('\0').filter(|part| !part.is_empty()).next_back().unwrap_or_default().to_string();
            let pid = self.numbers(window, "_NET_WM_PID").first().copied().unwrap_or(0);
            let rect = PixelRect::new(at.dst_x.into(), at.dst_y.into(), size.width.into(), size.height.into());
            Some((pid, WindowInfo { id: window, title, app, rect }))
        }

        /// Desktops, panels and menus are not something to record on their own.
        fn is_ordinary(&self, window: Window) -> bool {
            let types = self.numbers(window, "_NET_WM_WINDOW_TYPE");
            let ordinary = ["_NET_WM_WINDOW_TYPE_NORMAL", "_NET_WM_WINDOW_TYPE_DIALOG"];
            let hidden = self.atom("_NET_WM_STATE_HIDDEN").unwrap_or(0);
            (types.is_empty() || ordinary.iter().filter_map(|n| self.atom(n)).any(|a| types.contains(&a)))
                && !self.numbers(window, "_NET_WM_STATE").contains(&hidden)
        }
    }

    /// Without a compositor a transparent window is a black one.
    pub fn is_composited() -> bool {
        let owner = || {
            let (x, screen) = x11rb::connect(None).ok()?;
            let atom = x.intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes()).ok()?.reply().ok()?.atom;
            let owner = x.get_selection_owner(atom).ok()?.reply().ok()?.owner;
            Some(owner)
        };
        owner().is_some_and(|owner| owner != 0)
    }

    pub fn windows() -> Vec<(u32, WindowInfo)> {
        let Some(desktop) = Desktop::open() else { return Vec::new() };
        let stack = desktop.numbers(desktop.root, "_NET_CLIENT_LIST_STACKING");
        stack.into_iter().rev().filter(|w| desktop.is_ordinary(*w)).filter_map(|w| desktop.describe(w)).collect()
    }

    pub fn active() -> Option<(u32, WindowInfo)> {
        let desktop = Desktop::open()?;
        let window = *desktop.numbers(desktop.root, "_NET_ACTIVE_WINDOW").first().filter(|w| **w != 0)?;
        desktop.describe(window)
    }
}
