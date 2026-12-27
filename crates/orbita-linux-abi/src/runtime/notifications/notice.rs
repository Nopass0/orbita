//! Accept only the documented plain-text subset of the freedesktop
//! notification protocol. The guest never chooses Orbita's source identity,
//! icon, urgency or actions. Binary image hints are bounded and skipped.
use super::{Error, Result, wire::Reader};
use alloc::collections::VecDeque;
#[cfg(feature = "tools")]
use orbita_sdk::notification;
#[cfg(not(feature = "tools"))]
use crate::kernel::notification;

pub(super) const NAME: &str = "org.freedesktop.Notifications";
pub(super) const PATH: &str = "/org/freedesktop/Notifications";
pub(super) const ID: &str = ":1.0";
pub(super) const INTROSPECT: &str = r#"<node>
<interface name="org.freedesktop.Notifications">
<method name="GetServerInformation">
<arg type="s" direction="out"/><arg type="s" direction="out"/>
<arg type="s" direction="out"/><arg type="s" direction="out"/></method>
<method name="GetCapabilities"><arg type="as" direction="out"/></method>
<method name="Notify">
<arg type="s" direction="in"/><arg type="u" direction="in"/>
<arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="s" direction="in"/><arg type="as" direction="in"/>
<arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
<arg type="u" direction="out"/></method>
<method name="CloseNotification"><arg type="u" direction="in"/></method>
<signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
</interface></node>"#;

pub(super) trait Center {
    fn post(&mut self, replaces: u32, title: &str, body: &str) -> core::result::Result<u32, i64>;
    fn close(&mut self, id: u32) -> core::result::Result<(), i64>;
}

#[derive(Default)]
pub(super) struct Orbita {
    pub(super) accepted: u32,
}
impl Center for Orbita {
    fn post(&mut self, replaces: u32, title: &str, body: &str) -> core::result::Result<u32, i64> {
        let id = notification::post(replaces, title, body)?;
        self.accepted = self.accepted.saturating_add(1);
        Ok(id)
    }
    fn close(&mut self, id: u32) -> core::result::Result<(), i64> {
        notification::close(id)
    }
}

fn strings(mut array: Reader<'_>, max: usize) -> Result<()> {
    for _ in 0..max {
        if array.done() {
            return Ok(());
        }
        array.string()?;
    }
    array.done().then_some(()).ok_or(())
}

fn hints(mut array: Reader<'_>) -> Result<()> {
    for _ in 0..64 {
        if array.done() {
            return Ok(());
        }
        array.align(8)?;
        array.string()?;
        // Validate known scalar and image container layouts. Never follow
        // a URL, open a path, or allocate from image dimensions.
        match array.signature()? {
            "s" | "o" => {
                array.string()?;
            }
            "b" if array.u32()? < 2 => {}
            "i" | "u" => {
                array.u32()?;
            }
            "n" | "q" => {
                array.align(2)?;
                array.take(2)?;
            }
            "x" | "t" | "d" => {
                array.align(8)?;
                array.take(8)?;
            }
            "y" => {
                array.take(1)?;
            }
            "as" => strings(array.array(4)?, 64)?,
            "ay" => {
                array.array(1)?;
            }
            "(iiibiiay)" => {
                array.align(8)?;
                array.take(12)?;
                if array.u32()? > 1 {
                    return Err(());
                }
                array.take(8)?;
                array.array(1)?;
            }
            _ => return Err(()),
        }
    }
    array.done().then_some(()).ok_or(())
}

struct Notice<'a> {
    replaces: u32,
    title: &'a str,
    text: &'a str,
}

fn parse(bytes: &[u8]) -> Result<Notice<'_>> {
    let mut body = Reader::new(bytes);
    let _app_name = body.string()?;
    let replaces = body.u32()?;
    let _app_icon = body.string()?;
    let title = body.string()?;
    let text = body.string()?;
    strings(body.array(4)?, 64)?;
    hints(body.array(8)?)?;
    let _timeout = body.u32()?;
    if !body.done() || title.trim().is_empty() || title.len() > 160 || text.len() > 1024 {
        return Err(());
    }
    Ok(Notice {
        replaces,
        title,
        text,
    })
}

/// Each D-Bus connection can replace and close only notices it created.
/// Forget older handles without dismissing another client's notification.
#[derive(Default)]
pub(super) struct Notices(VecDeque<u32>);

impl Notices {
    pub(super) fn post(
        &mut self,
        body: &[u8],
        center: &mut impl Center,
    ) -> core::result::Result<u32, Error> {
        let msg = parse(body).map_err(|_| Error::Invalid)?;
        if msg.replaces != 0 && !self.0.contains(&msg.replaces) {
            return Err(Error::Denied);
        }
        let id = center
            .post(msg.replaces, msg.title, msg.text)
            .map_err(|_| Error::Denied)?;
        if id == 0 {
            return Err(Error::Denied);
        }
        self.0.retain(|&n| n != msg.replaces && n != id);
        if self.0.len() >= 64 {
            self.0.pop_front();
        }
        self.0.push_back(id);
        Ok(id)
    }

    pub(super) fn close(
        &mut self,
        id: u32,
        center: &mut impl Center,
    ) -> core::result::Result<(), Error> {
        if id == 0 || !self.0.contains(&id) {
            return Err(Error::Denied);
        }
        center.close(id).map_err(|_| Error::Denied)?;
        self.0.retain(|&n| n != id);
        Ok(())
    }
}
