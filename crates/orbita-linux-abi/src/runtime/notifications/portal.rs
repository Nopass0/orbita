//! Private, read-only Settings portal for an interactive Orbita window.
//! Do not proxy any requests to a session bus, start other portals, or use
//! a client's requested name as a file path or an environment variable.
use super::{
    Error,
    wire::{Message, Reader, Writer},
};

pub(super) const NAME: &str = "org.freedesktop.portal.Desktop";
pub(super) const PATH: &str = "/org/freedesktop/portal/desktop";
pub(super) const ID: &str = ":2.0";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const PROPS: &str = "org.freedesktop.DBus.Properties";
const GROUP: &str = "org.gnome.desktop.wm.preferences";
const KEY: &str = "button-layout";
const INTROSPECT: &str = r#"<node>
<interface name="org.freedesktop.portal.Settings">
<property name="version" type="u" access="read"/>
<method name="ReadAll">
<arg type="as" direction="in"/><arg type="a{sa{sv}}" direction="out"/></method>
<method name="ReadOne">
<arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="v" direction="out"/></method>
<method name="Read">
<arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="v" direction="out"/></method>
<signal name="SettingChanged">
<arg type="s"/><arg type="s"/><arg type="v"/></signal>
</interface></node>"#;

fn version(out: &mut Writer) {
    out.signature("u");
    out.u32(2);
}

fn layout(out: &mut Writer, client_frame: bool) {
    out.signature("s");
    // The GNOME format is "left-buttons:right-buttons". Enable the
    // original controls only after Orbita accepted the client's own frame.
    out.string(if client_frame {
        ":minimize,maximize,close"
    } else {
        ":"
    });
}

fn arguments(body: &[u8]) -> Result<(&str, &str), Error> {
    let mut args = Reader::new(body);
    let group = args.string().map_err(|_| Error::Invalid)?;
    let key = args.string().map_err(|_| Error::Invalid)?;
    if !args.done() {
        return Err(Error::Invalid);
    }
    Ok((group, key))
}

fn requested(body: &[u8]) -> Result<bool, Error> {
    let mut args = Reader::new(body);
    let mut list = args.array(4).map_err(|_| Error::Invalid)?;
    if !args.done() {
        return Err(Error::Invalid);
    }
    let mut include = list.done();
    while !list.done() {
        let filter = list.string().map_err(|_| Error::Invalid)?;
        include |= filter.is_empty()
            || filter == GROUP
            || filter
                .strip_suffix('*')
                .is_some_and(|prefix| GROUP.starts_with(prefix));
    }
    Ok(include)
}

pub(super) fn request(
    m: &Message<'_>,
    out: &mut Writer,
    client_frame: bool,
) -> Result<&'static str, Error> {
    match (m.interface, m.member, m.signature) {
        ("org.freedesktop.DBus.Introspectable", "Introspect", "") if m.body.is_empty() => {
            out.string(INTROSPECT);
            Ok("s")
        }
        (PROPS, "Get", "ss") => {
            if arguments(m.body)? != (SETTINGS, "version") {
                return Err(Error::NotFound);
            }
            version(out);
            Ok("v")
        }
        (PROPS, "GetAll", "s") => {
            let mut args = Reader::new(m.body);
            let interface = args.string().map_err(|_| Error::Invalid)?;
            if !args.done() {
                return Err(Error::Invalid);
            }
            if interface != SETTINGS {
                return Err(Error::Unknown);
            }
            out.dictionary(|out| {
                out.string("version");
                version(out);
            });
            Ok("a{sv}")
        }
        ("" | SETTINGS, "ReadOne" | "Read", "ss") => {
            if arguments(m.body)? != (GROUP, KEY) {
                return Err(Error::NotFound);
            }
            // The deprecated Read method returns two nested variants.
            if m.member == "Read" {
                out.signature("v");
            }
            layout(out, client_frame);
            Ok("v")
        }
        ("" | SETTINGS, "ReadAll", "as") => {
            let include = requested(m.body)?;
            out.dictionary(|out| {
                if include {
                    out.string(GROUP);
                    out.dictionary(|out| {
                        out.string(KEY);
                        layout(out, client_frame);
                    });
                }
            });
            Ok("a{sa{sv}}")
        }
        ("" | SETTINGS, "Read" | "ReadOne" | "ReadAll", _) => Err(Error::Invalid),
        _ => Err(Error::Unknown),
    }
}
