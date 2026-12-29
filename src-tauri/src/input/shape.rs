//! What the system pointer currently looks like.
//!
//! The recording hides the real pointer and draws its own, so the drawn one has
//! to turn into a hand over a link and an I-beam over text just as the real one
//! did. Shapes are reduced to the handful the renderer has artwork for.

/// Every shape the renderer can draw.
pub const SHAPES: [&str; 9] = [
    "arrow", "hand", "text", "crosshair", "grab", "resize-ew", "resize-ns", "resize-nwse", "resize-nesw",
];

#[cfg(target_os = "linux")]
pub struct ShapeProbe(Option<x11rb::rust_connection::RustConnection>);

/// What the screen being shared last said, on Wayland.
#[cfg(target_os = "linux")]
static SHARED: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
pub fn set(shape: &'static str) {
    *SHARED.lock().unwrap() = Some(shape);
}

#[cfg(target_os = "linux")]
impl ShapeProbe {
    pub fn new() -> Self {
        use x11rb::protocol::xfixes::ConnectionExt;
        if crate::capture::platform::is_wayland() {
            return Self(None);
        }
        let connection = x11rb::connect(None).ok().map(|(c, _)| c).filter(|c| {
            c.xfixes_query_version(5, 0).is_ok_and(|cookie| cookie.reply().is_ok())
        });
        Self(connection)
    }

    pub fn current(&mut self) -> Option<&'static str> {
        use x11rb::protocol::xfixes::ConnectionExt;
        let Some(connection) = &self.0 else { return *SHARED.lock().unwrap() };
        let reply = connection.xfixes_get_cursor_image_and_name().ok()?.reply().ok()?;
        // Themes that do not name their cursors leave this empty.
        Some(from_x11_name(&String::from_utf8_lossy(&reply.name)))
    }
}

/// Map an X cursor-theme name onto a shape.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn from_x11_name(name: &str) -> &'static str {
    match name {
        "pointer" | "hand" | "hand1" | "hand2" | "pointing_hand" => "hand",
        "text" | "xterm" | "ibeam" | "vertical-text" => "text",
        "crosshair" | "cross" | "tcross" | "cell" => "crosshair",
        "grab" | "grabbing" | "openhand" | "closedhand" | "fleur" | "move" | "all-scroll" => "grab",
        "ew-resize" | "col-resize" | "sb_h_double_arrow" | "e-resize" | "w-resize" | "left_side"
        | "right_side" | "size_hor" | "split_h" => "resize-ew",
        "ns-resize" | "row-resize" | "sb_v_double_arrow" | "n-resize" | "s-resize" | "top_side"
        | "bottom_side" | "size_ver" | "split_v" => "resize-ns",
        "nwse-resize" | "nw-resize" | "se-resize" | "top_left_corner" | "bottom_right_corner"
        | "size_fdiag" => "resize-nwse",
        "nesw-resize" | "ne-resize" | "sw-resize" | "top_right_corner" | "bottom_left_corner"
        | "size_bdiag" => "resize-nesw",
        _ => "arrow",
    }
}

#[cfg(target_os = "windows")]
pub struct ShapeProbe(Vec<(isize, &'static str)>);

#[cfg(target_os = "windows")]
impl ShapeProbe {
    pub fn new() -> Self {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        // Standard cursors are shared handles, so comparing handles is enough.
        let known = [
            (IDC_ARROW, "arrow"),
            (IDC_HAND, "hand"),
            (IDC_IBEAM, "text"),
            (IDC_CROSS, "crosshair"),
            (IDC_SIZEALL, "grab"),
            (IDC_SIZEWE, "resize-ew"),
            (IDC_SIZENS, "resize-ns"),
            (IDC_SIZENWSE, "resize-nwse"),
            (IDC_SIZENESW, "resize-nesw"),
        ];
        Self(
            known
                .into_iter()
                .map(|(id, name)| (unsafe { LoadCursorW(std::ptr::null_mut(), id) } as isize, name))
                .collect(),
        )
    }

    pub fn current(&mut self) -> Option<&'static str> {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let mut info: CURSORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if unsafe { GetCursorInfo(&mut info) } == 0 {
            return None;
        }
        let handle = info.hCursor as isize;
        // Custom cursors have no equivalent artwork; an arrow is the safe choice.
        Some(self.0.iter().find(|(h, _)| *h == handle).map_or("arrow", |(_, n)| n))
    }
}

/// macOS has no supported way to read another app's pointer, so it stays an arrow.
#[cfg(target_os = "macos")]
pub struct ShapeProbe;

#[cfg(target_os = "macos")]
impl ShapeProbe {
    pub fn new() -> Self {
        Self
    }

    pub fn current(&mut self) -> Option<&'static str> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_names_map_onto_drawable_shapes() {
        for name in ["pointer", "xterm", "col-resize", "size_bdiag", "", "something-new"] {
            assert!(SHAPES.contains(&from_x11_name(name)));
        }
        assert_eq!(from_x11_name("hand2"), "hand");
        assert_eq!(from_x11_name("unknown"), "arrow");
    }
}
