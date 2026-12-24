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
    activity_label: Option<String>,
    activity_label_id: Option<u32>,
    activity_icon: Option<u32>,
    main: bool,
    launcher: bool,
}

fn qualified(id: &str, name: &str) -> Result<String> {
    if !visible(name, 192) || name.contains(['/', ';', '[']) {
        return Err(Bad);
    }
    Ok(if name.starts_with('.') {
        format!("{id}{name}")
    } else if !name.contains('.') {
        format!("{id}.{name}")
    } else {
        String::from(name)
    })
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
                if let Some(Value::Reference(id)) = attrs.0.get("icon") {
                    info.icon = Some(*id);
                }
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
                if info.custom_application {
                    let name = qualified(&info.id, attrs.text("name").ok_or(Bad)?)?;
                    info.components.push(("Application", name));
                }
            }
            (_, _, "application") => return Err(Bad),
            (2, "application", "activity-alias" | "service" | "provider" | "receiver") => {
                if info.components.len() >= 256 {
                    return Err(Error::Limit);
                }
                let kind = match tag {
                    "service" => "Service",
                    "provider" => "Provider",
                    "receiver" => "Receiver",
                    _ => "Activity alias",
                };
                let name = qualified(&info.id, attrs.text("name").ok_or(Bad)?)?;
                info.components.push((kind, name));
            }
            (2, "application", "activity") => {
                self.activity = None;
                self.activity_label = None;
                self.activity_label_id = None;
                self.activity_icon = None;
                if self.disabled || !attrs.yes("enabled") {
                    return Ok(());
                }
                let class = qualified(&info.id, attrs.text("name").ok_or(Bad)?)?;
                if info.activities.len() >= 256 {
                    return Err(Error::Limit);
                }
                if info.activities.contains(&class) {
                    return Err(Bad);
                }
                info.activities.push(class.clone());
                if !attrs.yes("exported") {
                    return Ok(());
                }
                if self.label.is_none() && info.label == info.id {
                    if let Some(Value::Reference(id)) = attrs.0.get("label") {
                        self.activity_label_id = Some(*id);
                    } else {
                        self.activity_label = attrs
                            .text("label")
                            .filter(|s| visible(s, 96))
                            .map(String::from);
                    }
                }
                if let Some(Value::Reference(id)) = attrs.0.get("icon") {
                    self.activity_icon = Some(*id);
                }
                self.activity = Some(class);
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
            if self.info.launcher.is_some() {
                if let Some(id) = self.activity_icon {
                    self.info.icon = Some(id);
                }
                if let Some(id) = self.activity_label_id {
                    self.label = Some(id);
                }
                if let Some(label) = self.activity_label.take() {
                    self.info.label = label;
                }
            }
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
