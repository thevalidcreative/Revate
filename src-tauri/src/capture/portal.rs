//! Asking a Wayland desktop to share its screen.
//!
//! Wayland apps cannot read the screen by themselves. They ask the desktop
//! portal, which shows the user its own window for choosing a screen or window
//! and answers with a PipeWire stream.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{bail, Context, Result};
use futures_lite::future::block_on;
use futures_lite::StreamExt;
use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const DESKTOP: &str = "/org/freedesktop/portal/desktop";
const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";

/// Shown when the user closes the desktop's window without choosing.
pub const DECLINED: &str = "Nothing was chosen to record";

type Options<'a> = HashMap<&'a str, Variant<'a>>;

/// What may be chosen, in the portal's own numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Screen = 1,
    Window = 2,
}

/// How the pointer reaches us.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pointer {
    Hidden = 1,
    /// Drawn into the picture by the desktop.
    Drawn = 2,
    /// Its position and image come beside the picture.
    Separate = 4,
}

/// Permission to read one screen or window, until it is closed.
pub struct Share {
    connection: Connection,
    session: OwnedObjectPath,
    pub node: u32,
    pub pointer: Pointer,
}

impl Share {
    /// Ask the user. This waits until they have answered.
    pub fn ask(kind: Kind) -> Result<Self> {
        let connection = block_on(Connection::session()).context("the desktop's message bus is not running")?;
        let portal = block_on(Proxy::new(&connection, SERVICE, DESKTOP, SCREEN_CAST))
            .context("this desktop has no screen sharing portal")?;
        let modes: u32 = block_on(portal.get_property("AvailableCursorModes")).context(
            "this desktop cannot share its screen. Install the xdg-desktop-portal package made for it",
        )?;
        let pointer = [Pointer::Separate, Pointer::Drawn, Pointer::Hidden]
            .into_iter()
            .find(|p| modes & *p as u32 != 0)
            .unwrap_or(Pointer::Hidden);
        let kinds: u32 = block_on(portal.get_property("AvailableSourceTypes")).unwrap_or(1);
        if kinds & kind as u32 == 0 {
            bail!("this desktop can only share whole screens");
        }

        let created = request(&connection, "CreateSession", |portal, mut options| {
            options.insert("session_handle_token", unique().into());
            block_on(portal.call("CreateSession", &(options,)))
        })?;
        let session: String = created
            .get("session_handle")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| v.try_into().ok())
            .context("the desktop did not open a sharing session")?;
        let session: OwnedObjectPath = ObjectPath::try_from(session)?.into();
        // From here on, dropping it ends the session.
        let mut share = Self { connection: connection.clone(), session, node: 0, pointer };

        request(&connection, "SelectSources", |portal, mut options| {
            options.insert("types", (kind as u32).into());
            options.insert("multiple", false.into());
            options.insert("cursor_mode", (pointer as u32).into());
            block_on(portal.call("SelectSources", &(&share.session, options)))
        })?;
        let started = request(&connection, "Start", |portal, options| {
            block_on(portal.call("Start", &(&share.session, "", options)))
        })?;
        let streams: Vec<(u32, HashMap<String, OwnedVariant>)> = started
            .get("streams")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| v.try_into().ok())
            .context("the desktop did not say what it shares")?;
        share.node = streams.first().context(DECLINED)?.0;
        Ok(share)
    }

    /// A connection to PipeWire that can see only what is shared.
    pub fn remote(&self) -> Result<OwnedFd> {
        let portal = block_on(Proxy::new(&self.connection, SERVICE, DESKTOP, SCREEN_CAST))?;
        let fd: zbus::OwnedFd =
            block_on(portal.call("OpenPipeWireRemote", &(&self.session, Options::new())))?;
        Ok(fd.into())
    }

    /// Call `ended` when the user stops sharing from the desktop's own menu.
    pub fn on_end(&self, ended: impl FnOnce() + Send + 'static) -> Result<()> {
        let session = block_on(Proxy::new(
            &self.connection,
            SERVICE,
            self.session.clone(),
            "org.freedesktop.portal.Session",
        ))?;
        let mut closed = block_on(session.receive_signal("Closed"))?;
        std::thread::spawn(move || {
            // Also returns, without a message, once the connection is closed.
            if block_on(closed.next()).is_some() {
                ended();
            }
        });
        Ok(())
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let _ = block_on(self.connection.call_method(
            Some(SERVICE),
            &self.session,
            Some("org.freedesktop.portal.Session"),
            "Close",
            &(),
        ));
        let _ = block_on(self.connection.clone().close());
    }
}

fn unique() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("revate{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Make a portal call and wait for its answer, which arrives as a signal.
fn request(
    connection: &Connection,
    what: &str,
    call: impl FnOnce(&Proxy, Options) -> zbus::Result<OwnedObjectPath>,
) -> Result<HashMap<String, OwnedVariant>> {
    let token = unique();
    let sender = connection.unique_name().context("the message bus gave no name")?;
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let path = format!("{DESKTOP}/request/{sender}/{token}");
    // Listen first: the answer may come before the call returns.
    let pending = block_on(Proxy::new(connection, SERVICE, path, "org.freedesktop.portal.Request"))?;
    let mut answers = block_on(pending.receive_signal("Response"))?;
    let portal = block_on(Proxy::new(connection, SERVICE, DESKTOP, SCREEN_CAST))?;
    call(&portal, HashMap::from([("handle_token", token.into())]))
        .with_context(|| format!("the desktop refused to share its screen ({what})"))?;
    let answer = block_on(answers.next()).context("the desktop's message bus closed")?;
    let (code, results): (u32, HashMap<String, OwnedVariant>) = answer.body().deserialize()?;
    match code {
        0 => Ok(results),
        1 => bail!(DECLINED),
        _ => bail!("the desktop could not share its screen ({what})"),
    }
}
