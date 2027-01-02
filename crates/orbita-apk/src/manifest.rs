//! Android binary XML. MAIN/LAUNCHER and plain-text SEND/DEFAULT are
//! independent entry points. Never combine attributes from multiple filters.
mod returns;
#[cfg(test)]
mod tests;
use super::xml::{self, Attrs, Value, Visitor, visible};
use super::{Error, Error::Manifest as Bad, Info, Result, segment};
use alloc::{collections::BTreeSet, format, string::String};

#[derive(Default)]
struct Context {
    info: Info,
    returns: returns::Receiver,
    label: Option<u32>,
    manifest: bool,
    application: bool,
    disabled: bool,
    protected: bool,
    local_process: bool,
    seen_provider: bool,
    declared: BTreeSet<String>,
    exported: BTreeSet<String>,
    legacy_text: BTreeSet<String>,
    unknown_sdk: bool,
    current_alias: bool,
    alias: Option<String>,
    activity: Option<String>,
    activity_label: Option<String>,
    activity_label_id: Option<u32>,
    activity_icon: Option<u32>,
    application_theme: Option<u32>,
    main: bool,
    launcher: bool,
    send: bool,
    default_category: bool,
    mime_text: bool,
    other_data: bool,
}

pub(crate) fn qualified(id: &str, name: &str) -> Result<String> {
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

// Only an explicitly private, package-owned authority with the inherited
// local process is eligible. A reference, nested rule or service attribute
// must not be inferred as a harmless default from an unresolved value.
fn private_authority<'a>(attrs: &Attrs<'a>, package: &str) -> Option<&'a str> {
    if !attrs.yes("enabled")
        || !matches!(
            attrs.0.get("exported"),
            Some(Value::Integer(0) | Value::String("false" | "0"))
        )
        || attrs
            .0
            .keys()
            .any(|k| !matches!(*k, "name" | "authorities" | "enabled" | "exported"))
    {
        return None;
    }
    let authority = attrs.text("authorities")?;
    let suffix = authority.strip_prefix(package)?.strip_prefix('.')?;
    (authority.len() <= 220 && suffix.split('.').all(segment)).then_some(authority)
}

impl Visitor for Context {
    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        self.returns.observe(tag, depth, &attrs, &self.info.id);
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
                info.version_code_major = attrs.number("versionCodeMajor").unwrap_or(0);
                info.version = attrs
                    .text("versionName")
                    .filter(|v| visible(v, 80))
                    .map_or_else(|| format!("{}", info.version_code), String::from);
            }
            (0, _, _) | (_, _, "manifest") => return Err(Bad),
            (1, "manifest", "uses-sdk") => {
                info.min_sdk = attrs.number("minSdkVersion");
                info.target_sdk = attrs.number("targetSdkVersion");
                self.unknown_sdk |= ["minSdkVersion", "targetSdkVersion"]
                    .iter()
                    .any(|name| attrs.0.contains_key(*name) && attrs.number(name).is_none())
                    || info
                        .target_sdk
                        .or(info.min_sdk)
                        .is_some_and(|v| !(1..31).contains(&v));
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
                if let Some(Value::Reference(id)) = attrs.0.get("theme") {
                    self.application_theme = Some(*id);
                }
                self.disabled = !attrs.yes("enabled");
                self.protected = attrs.0.contains_key("permission");
                self.local_process = !self.disabled
                    && !self.protected
                    && !["process", "directBootAware", "isolatedProcess"]
                        .iter()
                        .any(|name| attrs.0.contains_key(*name));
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
                if attrs.0.contains_key("appComponentFactory") {
                    let name = qualified(&info.id, attrs.text("appComponentFactory").ok_or(Bad)?)?;
                    info.components.push(("AppComponentFactory", name));
                }
            }
            (_, _, "application") => return Err(Bad),
            (2, "application", "service" | "provider" | "receiver") => {
                if info.components.len() >= 256 {
                    return Err(Error::Limit);
                }
                let kind = match tag {
                    "service" => "Service",
                    // Only an explicit false can rule out startup. An
                    // unresolved resource is not proof of a disabled provider.
                    "provider"
                        if matches!(
                            attrs.0.get("enabled"),
                            Some(Value::Integer(0) | Value::String("false" | "0"))
                        ) =>
                    {
                        "Disabled provider"
                    }
                    "provider" => "Provider",
                    _ => "Receiver",
                };
                let name = qualified(&info.id, attrs.text("name").ok_or(Bad)?)?;
                if kind == "Provider" {
                    info.private_provider = if self.local_process && !self.seen_provider {
                        private_authority(&attrs, &info.id)
                            .map(|authority| (name.clone(), String::from(authority)))
                    } else {
                        None
                    };
                    self.seen_provider = true;
                }
                info.components.push((kind, name));
            }
            (3, "provider", _)
                if info
                    .components
                    .last()
                    .is_some_and(|(kind, _)| *kind == "Provider") =>
            {
                info.private_provider = None;
            }
            (2, "application", "activity" | "activity-alias") => {
                self.activity = None;
                self.alias = None;
                self.activity_label = None;
                self.activity_label_id = None;
                self.activity_icon = None;
                let class = qualified(&info.id, attrs.text("name").ok_or(Bad)?)?;
                if self.declared.len() >= 512 {
                    return Err(Error::Limit);
                }
                if !self.declared.insert(class.clone()) {
                    return Err(Bad);
                }
                let alias = tag == "activity-alias";
                self.current_alias = alias;
                if alias {
                    if info.components.len() >= 256 {
                        return Err(Error::Limit);
                    }
                    info.components.push(("Activity alias", class.clone()));
                }
                if self.disabled || !attrs.yes("enabled") {
                    return Ok(());
                }
                let can_launch =
                    !self.protected && !attrs.0.contains_key("permission") && attrs.yes("exported");
                let class = if alias {
                    if !can_launch || !attrs.0.contains_key("exported") {
                        return Ok(());
                    }
                    let target = qualified(&info.id, attrs.text("targetActivity").ok_or(Bad)?)?;
                    // No cross-package lookup, name fallback, recursion or
                    // forward resolution. Private, disabled and protected
                    // targets remain unavailable through an alias.
                    if !self.exported.contains(&target) {
                        return Ok(());
                    }
                    self.alias = Some(class);
                    target
                } else {
                    if info.activities.len() >= 256 {
                        return Err(Error::Limit);
                    }
                    info.activities.push(class.clone());
                    info.activity_themes.push(match attrs.0.get("theme") {
                        Some(Value::Reference(id)) => Some(*id),
                        None => self.application_theme,
                        _ => None,
                    });
                    info.activity_changes
                        .push(attrs.number("configChanges").unwrap_or(0));
                    info.activity_orientations
                        .push(attrs.number("screenOrientation").filter(|&v| v <= 14));
                    if !can_launch {
                        return Ok(());
                    }
                    if attrs.0.contains_key("exported") {
                        self.exported.insert(class.clone());
                    }
                    class
                };
                if alias || (self.label.is_none() && info.label == info.id) {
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
            (3, "activity" | "activity-alias", "intent-filter") => {
                self.main = false;
                self.launcher = false;
                self.send = false;
                self.default_category = false;
                self.mime_text = false;
                self.other_data = false;
            }
            (4, "intent-filter", "action") => {
                self.main |= attrs.text("name") == Some("android.intent.action.MAIN");
                self.send |= attrs.text("name") == Some("android.intent.action.SEND");
            }
            (4, "intent-filter", "category") => {
                self.launcher |= attrs.text("name") == Some("android.intent.category.LAUNCHER");
                self.default_category |=
                    attrs.text("name") == Some("android.intent.category.DEFAULT");
            }
            (4, "intent-filter", "data") => {
                if attrs.0.len() == 1
                    && matches!(attrs.text("mimeType"), Some("text/*" | "text/plain"))
                {
                    self.mime_text = true;
                } else {
                    // Do not interpret a scheme, URI grant, stream or file MIME as plain text.
                    self.other_data = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn leave(&mut self, tag: &str, depth: usize) {
        if depth == 3
            && tag == "intent-filter"
            && !self.current_alias
            && let Some(class) = &self.activity
            && self.exported.contains(class)
        {
            self.returns.finish(class);
        }
        if depth == 3
            && tag == "intent-filter"
            && self.send
            && self.default_category
            && self.mime_text
            && !self.other_data
            && !self.current_alias
            && self.info.text_receiver.is_none()
            && let Some(class) = &self.activity
        {
            if self.exported.contains(class) {
                self.info.text_receiver = Some(class.clone());
            } else if !self.main && !self.launcher {
                self.legacy_text.insert(class.clone());
            }
        }
        if depth == 3
            && tag == "intent-filter"
            && self.main
            && self.launcher
            && self.info.launcher.is_none()
        {
            self.info.launcher = self.activity.clone();
            if self.info.launcher.is_some() {
                self.info.launcher_alias = self.alias.take();
                if let Some(id) = self.activity_icon {
                    self.info.icon = Some(id);
                }
                if let Some(id) = self.activity_label_id {
                    self.label = Some(id);
                }
                if let Some(label) = self.activity_label.take() {
                    self.label = None;
                    self.info.label = label;
                }
            }
        }
        if depth == 2 && matches!(tag, "activity" | "activity-alias") {
            self.alias = None;
            self.activity = None
        }
    }
}

impl Context {
    // Before API 31, components with intent filters defaulted to exported.
    // Support this only for the same public, directly launchable Activity.
    // An implicit SEND-only, alias, protected or private target never qualifies.
    fn finish_text(&mut self) {
        if !self.unknown_sdk
            && self.info.text_receiver.is_none()
            && self.info.launcher_alias.is_none()
            && let Some(launcher) = self.info.launcher.as_ref()
            && self.legacy_text.contains(launcher)
        {
            self.info.text_receiver = Some(launcher.clone());
        }
    }
}

pub(super) fn read(data: &[u8]) -> Result<(Info, Option<u32>)> {
    let mut context = Context::default();
    xml::walk(data, &mut context)?;
    if !context.application {
        return Err(Bad);
    }
    context.finish_text();
    context.info.browser_callback = context.returns.endpoint(&context.info);
    Ok((context.info, context.label))
}
