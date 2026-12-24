//! Android binary XML. Only explicit Android attributes and a MAIN/LAUNCHER
//! pair nested under the same activity and intent-filter select an entry.
use super::xml::{self, Attrs, Value, Visitor, visible};
use super::{Error, Error::Manifest as Bad, Info, Result, segment};
use alloc::{format, string::String};

#[derive(Default)]
struct Context {
    info: Info,
    label: Option<u32>,
    manifest: bool,
    application: bool,
    disabled: bool,
    activity: Option<String>,
    main: bool,
    launcher: bool,
}

impl Visitor for Context {
    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        let info = &mut self.info;
        match (depth, parent, tag) {
            (0, "", "manifest") if !self.manifest => {
                self.manifest = true;
                let id = attrs.text("package").ok_or(Bad)?;
                if id.len() > 220 || !id.contains('.') || !id.split('.').all(segment) {
                    return Err(Bad);
                }
                info.id = String::from(id);
                info.version_code = attrs.number("versionCode").unwrap_or(0);
                info.version = attrs
                    .text("versionName")
                    .filter(|v| visible(v, 80))
                    .map_or_else(|| format!("{}", info.version_code), String::from);
            }
            (0, _, _) | (_, _, "manifest") => return Err(Bad),
            (1, "manifest", "uses-sdk") => {
                info.min_sdk = attrs.number("minSdkVersion");
                info.target_sdk = attrs.number("targetSdkVersion");
            }
            (
                1,
                "manifest",
                "uses-permission" | "uses-permission-sdk-23" | "uses-permission-sdk-m",
            ) => {
                let name = attrs.text("name").filter(|v| visible(v, 220)).ok_or(Bad)?;
                if info.permissions.len() >= 256 {
                    return Err(Error::Limit);
                }
                if !info.permissions.iter().any(|p| p == name) {
                    info.permissions.push(String::from(name));
                }
            }
            (1, "manifest", "application") if !self.application => {
                self.application = true;
                self.disabled = !attrs.yes("enabled");
                if let Some(Value::Reference(id)) = attrs.0.get("label") {
                    self.label = Some(*id);
                }
                info.label = String::from(
                    attrs
                        .text("label")
                        .filter(|s| visible(s, 96))
                        .unwrap_or(&info.id),
                );
                info.custom_application = attrs.0.contains_key("name")
                    && attrs.text("name") != Some("android.app.Application");
            }
            (_, _, "application") => return Err(Bad),
            (2, "application", "activity") => {
                self.activity = None;
                if self.disabled || !attrs.yes("enabled") || !attrs.yes("exported") {
                    return Ok(());
                }
                let name = attrs.text("name").filter(|n| visible(n, 192)).ok_or(Bad)?;
                self.activity = Some(if name.starts_with('.') {
                    format!("{}{name}", info.id)
                } else if !name.contains('.') {
                    format!("{}.{name}", info.id)
                } else {
                    String::from(name)
                });
            }
            (3, "activity", "intent-filter") => {
                self.main = false;
                self.launcher = false;
            }
            (4, "intent-filter", "action") => {
                self.main |= attrs.text("name") == Some("android.intent.action.MAIN")
            }
            (4, "intent-filter", "category") => {
                self.launcher |= attrs.text("name") == Some("android.intent.category.LAUNCHER")
            }
            _ => {}
        }
        Ok(())
    }

    fn leave(&mut self, tag: &str, depth: usize) {
        if depth == 3
            && tag == "intent-filter"
            && self.main
            && self.launcher
            && self.info.launcher.is_none()
        {
            self.info.launcher = self.activity.clone();
        }
        if depth == 2 && tag == "activity" {
            self.activity = None
        }
    }
}

pub(super) fn read(data: &[u8]) -> Result<(Info, Option<u32>)> {
    let mut context = Context::default();
    xml::walk(data, &mut context)?;
    if !context.application {
        return Err(Bad);
    }
    Ok((context.info, context.label))
}
