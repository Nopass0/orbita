//! Resolve all DEX declarations without class loading or a system class path.
//! Helpers expose static methods and constants. Final value classes expose
//! bounded integer methods. A single bounded WebChromeClient
//! can retain a reference to its owning Activity and receive alert events.
use super::*;
use alloc::collections::BTreeSet;

pub(super) mod capture;
mod custom;
mod selection;
pub(super) const MAX_CLASSES: usize = 32;

pub(super) struct Symbols {
    pub custom: Option<custom::Definition>,
    pub factory: Option<factory::Definition>,
    pub provider: Option<provider::Definition>,
    pub fragment: Option<fragments::Definition>,
    pub lineage: inheritance::Lineage,
    pub owner: usize,
    pub client: Option<usize>,
    pub listeners: BTreeMap<usize, listeners::Definition>,
    pub selections: BTreeMap<usize, selection::Base>,
    pub instances: BTreeMap<usize, u8>,
    pub fields: Vec<Option<Field>>,
    pub base_fields: BTreeMap<usize, usize>,
    pub public_contexts: BTreeSet<usize>,
    pub settings: Option<usize>,
    pub data: BTreeMap<usize, constants::Holder>,
    pub resource_ids: Vec<usize>,
    pub resource_inits: BTreeSet<usize>,
    pub bodies: BTreeMap<usize, Body>,
    pub screens: BTreeMap<usize, Handlers>,
    pub field_owners: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Handlers {
    pub has_click: bool,
    pub xml_clicks: BTreeMap<String, usize>,
    pub has_change: bool,
    pub has_preferences: bool,
    pub has_sensors: bool,
    pub sensor_callbacks: [Option<usize>; 2],
    pub has_seek: bool,
    pub has_radio: bool,
    pub radio: Option<usize>,
    pub seek: [Option<usize>; 3],
    pub has_long: bool,
    pub has_drag: bool,
    pub drag: Option<usize>,
    pub has_watcher: bool,
    pub has_selected: bool,
    pub has_item: bool,
    pub watcher: [Option<usize>; 3],
    pub selected: Option<usize>,
    pub nothing: Option<usize>,
    pub item_click: Option<usize>,
    pub list: bool,
    pub init: Option<usize>,
    pub create: Option<usize>,
    pub click: Option<usize>,
    pub change: Option<usize>,
    pub preference_change: Option<usize>,
    pub long_click: Option<usize>,
    pub list_click: Option<usize>,
    pub key_handlers: [Option<usize>; 2],
    pub permission_result: Option<usize>,
    pub activity_result: Option<usize>,
    pub configuration: Option<usize>,
    pub phases: [Option<usize>; Phase::COUNT],
}

impl Handlers {
    pub fn resolve(self) -> Result<Screen> {
        if self.has_click != self.click.is_some()
            || self.has_change != self.change.is_some()
            || self.has_preferences != self.preference_change.is_some()
            || self.sensor_callbacks.iter().any(|cb| self.has_sensors != cb.is_some())
            || self.has_drag != self.drag.is_some()
            || self.has_long != self.long_click.is_some()
            || self.has_item != self.item_click.is_some()
            || self.has_selected != self.selected.is_some()
            || self.has_selected != self.nothing.is_some()
            || self.has_radio != self.radio.is_some()
            || self.seek.iter().any(|m| self.has_seek != m.is_some())
            || self.watcher.iter().any(|m| self.has_watcher != m.is_some())
        {
            return Err(Error::Framework);
        }
        Ok(Screen {
            init: self.init.ok_or(Bad)?,
            create: self.create.ok_or(Error::Launcher)?,
            click: self.click,
            change: self.change,
            preference_change: self.preference_change,
            long_click: self.long_click,
            drag: self.drag,
            list_click: self.list_click,
            list_activity: self.list,
            key_handlers: self.key_handlers,
            permission_result: self.permission_result,
            activity_result: self.activity_result,
            configuration: self.configuration,
            phases: self.phases,
            sensor_listener: self.sensor_callbacks[0],
            changes: 0,
            orientation: None,
            manifest_slot: None,
            radio: self.radio,
            seek: if let [Some(start), Some(progress), Some(stop)] = self.seek {
                Some([start, progress, stop])
            } else {
                None
            },
            watcher: if let [Some(before), Some(changed), Some(after)] = self.watcher {
                Some([before, changed, after])
            } else {
                None
            },
            selected: self.selected,
            item_click: self.item_click,
        })
    }
}

fn integer(d: &File<'_>, at: &mut usize) -> Result<i32> {
    // encoded_value, VALUE_INT. Its smallest signed encoding may be just
    // one byte. Sign extend only after consuming the declared payload.
    let tag = d.at(*at, 1)?[0];
    *at += 1;
    let n = usize::from(tag >> 5) + 1;
    if tag & 31 != 4 || n > 4 {
        return Err(Error::Version);
    }
    let mut bytes = [0; 4];
    bytes[..n].copy_from_slice(d.at(*at, n)?);
    *at += n;
    let shift = (4 - n) * 8;
    Ok(i32::from_le_bytes(bytes) << shift >> shift)
}

// VALUE_LONG is little endian with one to eight signed bytes.
fn encoded_long(d: &File<'_>, at: &mut usize) -> Result<i64> {
    let tag = d.at(*at, 1)?[0];
    if tag & 31 != 0x06 {
        return Err(Error::Version);
    }
    let n = usize::from(tag >> 5) + 1;
    let mut bytes = [0; 8];
    bytes[..n].copy_from_slice(d.at(*at + 1, n)?);
    *at += n + 1;
    let shift = (8 - n) * 8;
    Ok(i64::from_le_bytes(bytes) << shift >> shift)
}

// A final String field can hold a DEX string pool index. No static
// initializer, object construction or lookup in a host class is required.
fn literal(d: &File<'_>, at: &mut usize, count: usize) -> Result<u16> {
    let tag = d.at(*at, 1)?[0];
    let n = usize::from(tag >> 5) + 1;
    if tag & 31 != 0x17 || n > 4 {
        return Err(Error::Version);
    }
    let mut bytes = [0u8; 4];
    bytes[..n].copy_from_slice(d.at(*at + 1, n)?);
    let index = u32::from_le_bytes(bytes) as usize;
    if index >= count {
        return Err(Bad);
    }
    *at += 1 + n;
    u16::try_from(index).map_err(|_| Bad)
}

struct Member<'a> {
    class: usize,
    ty: &'a str,
    kind: Option<Field>,
}

fn builtin(owner: &str, name: &str, ty: &str) -> Option<Field> {
    if matches!(owner, "Landroid/widget/LinearLayout$LayoutParams;" |
        "Landroid/view/ViewGroup$MarginLayoutParams;") && name == "topMargin" && ty == "I" {
        return Some(Field::LayoutTopMargin);
    }
    if (owner, name, ty) == ("Landroid/view/WindowManager$LayoutParams;", "screenBrightness", "F") {
        return Some(Field::WindowBrightness);
    }
    crate::device::field(owner, name, ty)
        .or_else(|| bytes::field(owner, name, ty))
        .or_else(|| chars::field(owner, name, ty))
        .or_else(|| graphics::field(owner, name, ty))
        .or_else(|| sensors::field(owner, name, ty))
        .or_else(|| display::field(owner, name, ty))
        .or_else(|| catalog::field(owner, name, ty))
        .or_else(|| provider::authority::field(owner, name, ty))
}

// DEX may supply an encoded null when the field precedes a constant.
// There is no context value in the file and no static code is executed.
fn context_field(access: usize, initial: Option<u8>) -> Result<Field> {
    if !matches!(access, 8 | 9 | 10 | 12) || !matches!(initial, None | Some(0x1e)) {
        return Err(Error::Framework);
    }
    Ok(Field::AppContext)
}

fn resource_class(name: &str, root: &str) -> bool {
    if name.starts_with("Landroid/") || name.starts_with("Ljava/") {
        return false;
    }
    let Some(rest) = name
        .strip_prefix(root)
        .and_then(|tail| tail.strip_suffix(';'))
    else {
        return false;
    };
    rest.is_empty()
        || rest.strip_prefix('$').is_some_and(|ty| {
            !ty.is_empty() && ty.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
}

pub(super) fn read(
    unit: &Tables<'_>,
    hierarchy: &inheritance::Hierarchy<'_>,
    application_id: &str,
) -> Result<Symbols> {
    let d = &unit.d;
    let strings = &unit.strings;
    let types = unit.type_names();
    let methods = &unit.methods;
    let string = |i: usize| strings.get(i).map(String::as_str).ok_or(Bad);
    let class = |i: usize| types.get(i).copied().ok_or(Bad);
    let activity = hierarchy.launcher.as_str();
    let declared = &hierarchy.declared;
    let package = activity.rsplit_once('/').map_or("", |(p, _)| p);
    let resources = format!("L{}/R", application_id.replace('.', "/"));
    let mut symbols = Symbols {
        custom: None,
        factory: None,
        provider: None,
        fragment: None,
        lineage: inheritance::Lineage::default(),
        owner: usize::MAX,
        client: None,
        listeners: BTreeMap::new(),
        selections: selection::read(unit, hierarchy)?,
        instances: BTreeMap::new(),
        fields: Vec::new(),
        base_fields: BTreeMap::new(),
        public_contexts: BTreeSet::new(),
        settings: None,
        data: BTreeMap::new(),
        resource_ids: Vec::new(),
        resource_inits: BTreeSet::new(),
        bodies: BTreeMap::new(),
        screens: BTreeMap::new(),
        field_owners: Vec::new(),
    };
    let mut fields = Vec::new();
    let mut field_ids = BTreeSet::new();
    for at in d.section(80, 8, MAX_FIELDS)? {
        let owner = d.u16(at)?;
        let ty = class(d.u16(at + 2)?)?;
        let name = string(d.word(at + 4)?)?;
        // An undeclared duplicate cannot masquerade as an inherited field.
        if !field_ids.insert((class(owner)?, name, ty)) {
            return Err(Bad);
        }
        fields.push(Member {
            class: owner,
            ty,
            kind: builtin(class(owner)?, name, ty),
        });
    }
    drop(field_ids);
    symbols.custom = custom::read(unit, package, &mut fields, &mut symbols.bodies)?;
    for def in d.section(96, 32, MAX_CLASSES)? {
        let owner = d.word(def)?;
        let name = class(owner)?;
        if matches!(name, looper::HANDLER | looper::LOOPER | looper::RUNNABLE) {
            return Err(Error::Framework);
        }
        if LoaderClass::resolve(name).is_some() {
            return Err(Error::Framework);
        }
        let parent_id = d.word(def + 8)?;
        let parent = class(parent_id)?;
        if symbols.custom.as_ref().is_some_and(|v| v.owner == owner) {
            if name == activity || declared.contains(name) || hierarchy.application.contains(name)
                || hierarchy.instances.contains_key(name) || hierarchy.bases.contains_key(name)
                || Some(name) == hierarchy.provider || Some(name) == hierarchy.factory || parent != VIEW {
                return Err(Error::Framework);
            }
            continue;
        }
        if symbols.selections.contains_key(&owner) {
            if declared.contains(name) || name == activity || hierarchy.application.contains(name) {
                return Err(Bad);
            }
            continue;
        }
        let selection = symbols.selections.get(&parent_id);
        if Some(name) == hierarchy.provider {
            let provider =
                provider::Definition::read(unit, def, &mut symbols.bodies, &hierarchy.instances)?;
            for (id, kind) in provider.slots() {
                let member = fields.get_mut(usize::from(id)).ok_or(Bad)?;
                if member.class != owner || member.kind.replace(kind).is_some() {
                    return Err(Error::Framework);
                }
            }
            symbols.provider = Some(provider);
            continue;
        }
        if Some(name) == hierarchy.factory {
            symbols.factory = Some(factory::Definition::read(unit, def, &mut symbols.bodies)?);
            continue;
        }
        let entry = name == activity;
        let screen = entry || declared.contains(name);
        let access = hierarchy.bases.get(name).copied();
        let base = access.is_some();
        let needs_public = access.is_some_and(|a| a.needs_public);
        let flags = d.word(def + 4)?;
        let application = hierarchy.application.contains(name);
        if matches!(parent, fragments::CLASS | fragments::SETTINGS) {
            if package.is_empty() || base || screen || application || symbols.fragment.is_some() {
                return Err(Error::Framework);
            }
            let page = fragments::Definition::read(unit, def, package, &mut symbols.bodies)?;
            if let Some((id, value)) = page.zero {
                let member = fields.get_mut(usize::from(id)).ok_or(Bad)?;
                if member.class != owner || member.kind.replace(value).is_some() {
                    return Err(Error::Framework);
                }
            }
            for (&id, &slot) in &page.slots {
                let member = fields.get_mut(usize::from(id)).ok_or(Bad)?;
                if member.class != owner || member.kind.replace(Field::Fragment(slot)).is_some() {
                    return Err(Error::Framework);
                }
            }
            symbols.fragment = Some(page);
            continue;
        }
        if application {
            hierarchy.application.check_class(name, flags)?;
        }
        if base || (screen && !matches!(parent, ACTIVITY | LIST_ACTIVITY)) {
            symbols
                .lineage
                .record(owner, parent_id, flags & 1 != 0, access);
        }
        // A base may be abstract. It must declare its concrete constructor,
        // and either declare a concrete onCreate or inherit it unchanged.
        if base
            && (flags & !(0x1000 | 0x400 | 1) != 0 // synthetic, abstract, public
                || (needs_public && flags & 1 == 0)
                || d.word(def + 12)? != 0
                || d.word(def + 28)? != 0)
        {
            return Err(Error::Framework);
        }
        // An abstract static utility class may own Context slots. It
        // cannot be instantiated, define interfaces or supply an instance
        // hierarchy. Check all its fields and methods below.
        let abstract_holder = !base
            && !screen
            && !application
            && flags & 0x400 != 0
            && flags & !(0x1000 | 0x400 | 1) == 0
            && parent == "Ljava/lang/Object;"
            && d.word(def + 12)? == 0
            && d.word(def + 24)? != 0;
        if !base && !application && !abstract_holder && flags & 0x600 != 0 {
            return Err(Bad);
        }
        let client = !screen && parent == web::CHROME;
        if client && (!web::client_name(name) || symbols.client.replace(owner).is_some()) {
            return Err(Error::Framework);
        }
        // AAPT may generate R in the manifest namespace even when the
        // entry Activity lives in a different Java package. Only admit
        // field holders there. They cannot define helpers or Activities.
        let resource_only = !screen
            && !base
            && !client
            && !application
            && name.rsplit_once('/').map(|(p, _)| p) != Some(package)
            && !application_id.is_empty()
            && resource_class(name, &resources);
        let relocated = !entry
            && !base
            && !client
            && !application
            && !resource_only
            && (package.is_empty()
                || name.rsplit_once('/').map(|(p, _)| p) != Some(package)
                || !name.ends_with(';')
                || name.starts_with("Landroid/")
                || name.starts_with("Ljava/"));
        // A moved listener still needs a verified owner in this DEX.
        // Fragment ownership is checked again after all definitions.
        let captured = if relocated {
            if screen {
                return Err(Error::Framework);
            }
            match capture::read(unit, def)? {
                capture::Owner::Fragment(id) => Some((id, ListenerKind::Document)),
                capture::Owner::PreferenceFragment(id) => Some((id, ListenerKind::Preference)),
                host => {
                    let id = host.activity()?;
                    if class(id)? != activity && !declared.contains(class(id)?) {
                        return Err(Error::Framework);
                    }
                    Some((id, ListenerKind::Activity))
                }
            }
        } else {
            None
        };
        if screen {
            if symbols.screens.len() >= 8 {
                return Err(Error::Limit);
            }
            symbols.screens.insert(
                owner,
                Handlers {
                    list: parent == LIST_ACTIVITY,
                    ..Default::default()
                },
            );
            if entry {
                symbols.owner = owner;
            }
        } else if application {
            if d.word(def + 12)? != 0 || d.word(def + 28)? != 0 {
                return Err(Error::Framework);
            }
        } else if !client && !base && selection.is_none() && parent != "Ljava/lang/Object;" {
            return Err(Error::Framework);
        }
        let interfaces = d.word(def + 12)?;
        let listener = selection.is_some()
            || interfaces != 0 && !screen && !client && !resource_only;
        if let Some(parent) = selection {
            let outer = class(parent.host)?.strip_suffix(';').ok_or(Bad)?;
            if interfaces != 0 || flags & !0x1011 != 0 || screen || base || client || relocated
                || application || resource_only || d.word(def + 28)? != 0
                || !name.strip_prefix(outer).is_some_and(|s| s.starts_with('$') && s.len() > 2)
            {
                return Err(Error::Framework);
            }
            let mut handler = listeners::Definition::new(parent.host, false, ListenerKind::Selection);
            handler.parent = Some(parent_id);
            if symbols.listeners.insert(owner, handler).is_some() {
                return Err(Bad);
            }
        } else if listener {
            d.data(interfaces, 4)?;
            let (host, kind) = if let Some(link) = captured {
                link
            } else {
                (
                    types
                        .iter()
                        .position(|ty| {
                            (*ty == activity || declared.contains(*ty))
                                && ty
                                    .strip_suffix(';')
                                    .and_then(|prefix| name.strip_prefix(prefix))
                                    .is_some_and(|part| part.starts_with('$') && part.len() > 2)
                        })
                        .ok_or(Error::Framework)?,
                    ListenerKind::Activity,
                )
            };
            if d.word(interfaces)? != 1 {
                return Err(Error::Framework);
            }
            let kind = match (kind, class(d.u16(interfaces + 4)?)?) {
                (ListenerKind::Activity, looper::RUNNABLE) if !relocated => ListenerKind::Runnable,
                (ListenerKind::Preference, PREFERENCE_CLICK) => kind,
                (ListenerKind::Activity | ListenerKind::Document, LISTENER) => kind,
                _ => return Err(Error::Framework),
            };
            symbols
                .listeners
                .insert(owner, listeners::Definition::new(host, relocated, kind));
        } else if interfaces != 0 {
            d.data(interfaces, 4)?;
            let count = d.word(interfaces)?;
            let handler = symbols.screens.get_mut(&owner).ok_or(Error::Framework)?;
            if !(1..=8).contains(&count) {
                return Err(Error::Framework);
            }
            for i in 0..count {
                match class(d.u16(interfaces + 4 + 2 * i)?)? {
                    sensors::LISTENER if !handler.has_sensors => handler.has_sensors = true,
                    RADIO_LISTENER if !handler.has_radio => handler.has_radio = true,
                    SEEK_LISTENER if !handler.has_seek => handler.has_seek = true,
                    WATCHER if !handler.has_watcher => handler.has_watcher = true,
                    SELECTION if !handler.has_selected => handler.has_selected = true,
                    ITEM_CLICK if !handler.has_item => handler.has_item = true,
                    LISTENER if !handler.has_click => handler.has_click = true,
                    CHECKED_LISTENER if !handler.has_change => handler.has_change = true,
                    preferences::LISTENER if !handler.has_preferences => {
                        handler.has_preferences = true
                    }
                    DRAG_LISTENER if !handler.has_drag => handler.has_drag = true,
                    LONG_LISTENER if !handler.has_long => handler.has_long = true,
                    _ => return Err(Error::Framework),
                }
            }
        }
        let mut at = d.word(def + 24)?;
        if at == 0
            && !application
            && !screen
            && !base
            && !client
            && !listener
            && d.word(def + 28)? == 0
        {
            continue;
        }
        d.data(at, 1)?;
        let (statics, instances, direct, virtuals) = (
            d.leb(&mut at)?,
            d.leb(&mut at)?,
            d.leb(&mut at)?,
            d.leb(&mut at)?,
        );
        // AAPT2's non-final holders have a public constructor and a
        // separate static initializer. Restrict this form even when R
        // lives in the same Java package as the launcher.
        let ids = direct == 2
            && !application_id.is_empty()
            && parent == "Ljava/lang/Object;"
            && resource_class(name, &resources)
            && matches!(
                name.strip_prefix(&resources),
                Some("$layout;" | "$string;" | "$id;" | "$color;")
            );
        if ids && (d.word(def + 4)? != 0x11 || interfaces != 0 || statics == 0) {
            return Err(Error::Framework);
        }
        // Some AAPT2/D8 builds put all static integers in static_values
        // and emit only a private empty constructor. An Activity in another
        // DEX references the fields by owner/name/type, never by local index.
        let encoded_ids = !ids
            && direct <= 1
            && !application_id.is_empty()
            && resource_class(name, &resources)
            && matches!(name.strip_prefix(&resources),
                Some("$layout;" | "$string;" | "$id;" | "$color;" | "$drawable;" | "$mipmap;" | "$dimen;" | "$style;"))
            && parent == "Ljava/lang/Object;"
            && d.word(def + 4)? == 0x11
            && statics > 0 && instances == 0 && virtuals == 0 && interfaces == 0;
        let resource_only = resource_only || ids || encoded_ids;
        let instance = hierarchy.instances.get(name).copied();
        let helper = !screen
            && !base
            && !client
            && !application
            && !listener
            && !resource_only
            && instance.is_none();
        let mut settings = None;
        if helper
            && statics != 0
            && parent == "Ljava/lang/Object;"
            && let Some((id, _)) = methods.iter().enumerate().find(|(_, m)| {
                m.class == owner && strings.get(m.name).is_some_and(|name| name == "<clinit>")
            })
        {
            if fields.iter().any(|f| f.class == owner && constants::kind(f.ty).is_some()) {
                if !matches!(flags, 0 | 1 | 0x10 | 0x11)
                    || interfaces != 0 || instances != 0 || virtuals != 0
                    || direct < 2 || statics > constants::MAX_FIELDS
                    || symbols.data.insert(owner, constants::Holder::new(id)).is_some()
                {
                    return Err(Error::Framework);
                }
            } else if flags & !0x11 != 0
                || flags & 1 == 0
                || interfaces != 0
                || instances != 0
                || virtuals != 0
                || !(1..=2).contains(&direct)
                || statics > settings::MAX_FIELDS
                || d.word(def + 28)? != 0
                || hierarchy.application.descriptor().is_none()
                || symbols.settings.replace(id).is_some()
            {
                return Err(Error::Framework);
            }
            else { settings = Some(id); }
        }
        if let Some(id) = instance {
            if screen
                || base
                || client
                || application
                || listener
                || resource_only
                || !instances::layout(statics, instances, direct, virtuals)
            {
                return Err(Error::Framework);
            }
            symbols.instances.insert(owner, id);
        }
        if abstract_holder && (!helper || statics == 0 || direct == 0) {
            return Err(Error::Framework);
        }
        if resource_only && ((!ids && direct > 1) || instances != 0 || virtuals != 0) {
            return Err(Error::Framework);
        }
        if statics > fields.len()
            || instances > fields.len()
            || direct > 128
            || virtuals > 128
            || (!screen
                && !base
                && !client
                && !listener
                && !application
                && instance.is_none()
                && (instances != 0 || virtuals != 0))
            || (base && (statics != 0 || direct != 1 || virtuals > 1))
            || (application
                && (statics > application::owner::MAX_SLOTS
                    || instances != 0
                    || !(1..=2).contains(&direct)
                    || virtuals > 2))
            || (listener
                && !symbols.listeners[&owner].layout(
                    statics,
                    instances,
                    direct,
                    virtuals,
                    d.word(def + 28)?,
                ))
            || (client && (instances > 1 || statics > 0))
        {
            return Err(Error::Version);
        }
        let mut values = d.word(def + 28)?;
        let supplied = if values == 0 {
            0
        } else {
            d.data(values, 1)?;
            d.leb(&mut values)?
        };
        if supplied > statics || (encoded_ids && supplied != statics) {
            return Err(Bad);
        }
        let mut slots = Vec::new();
        let mut has_ints = false;
        for (is_static, count) in [(true, statics), (false, instances)] {
            let mut key = 0usize;
            for i in 0..count {
                key = key.checked_add(d.leb(&mut at)?).ok_or(Bad)?;
                let access = d.leb(&mut at)?;
                let member = fields.get_mut(key).ok_or(Bad)?;
                if member.class != owner || member.kind.is_some() || (access & 8 != 0) != is_static
                {
                    return Err(Bad);
                }
                if abstract_holder && (!is_static || member.ty != CONTEXT) {
                    return Err(Error::Framework);
                }
                if resource_only
                    && (!is_static
                        || member.ty != "I"
                        || (encoded_ids && !matches!(access, 0x9 | 0x19))
                        || (if ids { access != 9 } else { i >= supplied }))
                {
                    return Err(Error::Framework);
                }
                if listener && access & 0x10 == 0 {
                    return Err(Error::Framework);
                }
                if let Some(holder) = symbols.data.get_mut(&owner) {
                    if !is_static || access & 0x10 == 0 {
                        return Err(Error::Framework);
                    }
                    if let Some(kind) = constants::kind(member.ty) {
                        // Encoded nulls fill the gaps before literal fields.
                        if access != 0x1a { return Err(Error::Framework); }
                        if i < supplied {
                            if d.at(values, 1)? != [0x1e] { return Err(Error::Framework); }
                            values += 1;
                        }
                        holder.fields.push(u16::try_from(key).map_err(|_| Error::Limit)?);
                        member.kind = Some(Field::Constant(kind));
                        continue;
                    }
                    if !matches!(member.ty, "I" | "Z" | STRING) {
                        return Err(Error::Framework);
                    }
                }
                let kind = match (is_static, member.ty) {
                    (true, ty) if listener => symbols
                        .listeners
                        .get_mut(&owner)
                        .ok_or(Bad)?
                        .static_field(flags, access, name, ty, key)?,
                    (true, looper::HANDLER) if application => {
                        application::owner::handler(flags, access)?
                    }
                    (true, ty @ ("I" | "Z" | "J")) if application => {
                        application::numbers::field(ty, flags, access)?
                    }
                    (true, ty) if application => {
                        if ty == CONTEXT && flags & access & 1 != 0 {
                            symbols.public_contexts.insert(key);
                        }
                        application::owner::slot(name, ty, access)?
                    }
                    (true, ty) if settings.is_some() => settings::field(ty, flags, access)?,
                    (false, "J")
                        if instance.is_some()
                            && instances == 3
                            && direct == 1
                            && matches!(access, 0x10 | 0x11 | 0x12 | 0x14) =>
                    {
                        Field::MemberLong(instance.ok_or(Bad)?, i as u8)
                    }
                    (false, "I") if instance.is_some() => {
                        instances::integer(instance.ok_or(Bad)?, i, access)?
                    }
                    (false, "[I") if instance.is_some() && !has_ints && access & 0x10 != 0 => {
                        let class = instance.ok_or(Bad)?;
                        instances::integer(class, i, access)?;
                        has_ints = true;
                        Field::MemberInts(class, i as u8)
                    }
                    _ if instance.is_some() => return Err(Error::Framework),
                    (false, ty) if screen && access == 2 && hierarchy.instances.contains_key(ty) => {
                        Field::CreatedInstance(hierarchy.instances[ty])
                    }
                    (false, ty) if screen && hierarchy.instances.contains_key(ty) => {
                        if !matches!(access, 0x10 | 0x11 | 0x12 | 0x14) {
                            return Err(Error::Framework);
                        }
                        Field::Instance(hierarchy.instances[ty])
                    }
                    (false, ty) if listener && ty == class(symbols.listeners[&owner].owner)? => {
                        Field::ListenerOwner
                    }
                    (false, preferences::STORE) if listener => return Err(Error::Framework),
                    (false, ty) if client && ty == activity => Field::ClientOwner,
                    _ if client => return Err(Error::Framework),
                    (false, web::CALLBACK) if entry => Field::WebCallback,
                    (false, looper::HANDLER) if screen => Field::Handler,
                    (false, looper::RUNNABLE) if screen => Field::Runnable,
                    (false, web::WEB | camera::IMAGE) if screen => Field::View,
                    (false, ty) if screen && symbols.custom.as_ref().is_some_and(|v| types[v.owner] == ty) => {
                        Field::CustomView
                    }
                    (false, ty) if screen && Graphic::class(ty).is_some() => {
                        Field::Graphic(Graphic::class(ty).ok_or(Bad)?)
                    }
                    (true, CONTEXT) if helper && inheritance::valid_base(name) => {
                        let initial = if i < supplied {
                            let tag = d.at(values, 1)?[0];
                            values += 1;
                            Some(tag)
                        } else {
                            None
                        };
                        context_field(access, initial)?
                    }
                    (true, "J") if screen && access & 0x10 != 0 => {
                        Field::StaticLong(if i < supplied { encoded_long(d, &mut values)? } else { 0 })
                    }
                    (true, "I") => Field::Static(if i < supplied {
                        integer(d, &mut values)?
                    } else {
                        0
                    }),
                    // VALUE_BOOLEAN encodes the value in value_arg, without payload.
                    (true, "Z") if access & 0x10 != 0 => {
                        let value = if i < supplied {
                            let tag = d.at(values, 1)?[0];
                            values += 1;
                            match tag {
                                0x1f => false,
                                0x3f => true,
                                _ => return Err(Error::Version),
                            }
                        } else {
                            false
                        };
                        Field::StaticBoolean(value)
                    }
                    (true, STRING) if i < supplied && access & 0x10 != 0 => {
                        Field::Literal(literal(d, &mut values, strings.len())?)
                    }
                    (true, ty @ (STRING_ARRAY | "[D")) if screen && access & 0x10 != 0 => {
                        // VALUE_NULL fills gaps when a subsequent field has
                        // an encoded constant. The checked <clinit> still
                        // must supply every item of the array.
                        if i < supplied {
                            if d.at(values, 1)? != [0x1e] {
                                return Err(Error::Version);
                            }
                            values += 1;
                        }
                        if ty == STRING_ARRAY {
                            Field::Strings(None)
                        } else {
                            Field::Doubles(None)
                        }
                    }
                    (false, collections::LIST | collections::ARRAY) if screen => {
                        Field::Group(GroupKind::List)
                    }
                    (false, collections::SET | collections::HASH_SET) if screen => {
                        Field::Group(GroupKind::HashSet)
                    }
                    (false, collections::LINKED_SET) if screen => {
                        Field::Group(GroupKind::LinkedHashSet)
                    }
                    (false, collections::MAP | collections::HASH_MAP) if screen => {
                        Field::Group(GroupKind::HashMap)
                    }
                    (false, collections::LINKED_MAP) if screen => {
                        Field::Group(GroupKind::LinkedHashMap)
                    }
                    (false, ty) if screen && TimeKind::field(ty).is_some() => {
                        Field::Time(TimeKind::field(ty).ok_or(Bad)?)
                    }
                    (false, collections::ATOMIC) if screen => Field::Group(GroupKind::Atomic),
                    (false, ty @ (collections::NUMBER | collections::FLAG)) if screen => {
                        Field::Group(GroupKind::Scalar(ScalarKind::of(ty).ok_or(Bad)?))
                    }
                    (false, "I" | "Z") => Field::Int,
                    (false, "F") if screen => Field::Float,
                    (false, "[F") if screen => Field::FloatArray,
                    (false, "J" | "D") if screen => Field::Wide,
                    (
                        false,
                        TEXT | BUTTON | EDIT | CHECKBOX | SWITCH | RADIO | RADIO_GROUP
                        | TOGGLE_BUTTON | SEEK | PROGRESS | COMPOUND | LAYOUT | SCROLL | VIEW
                        | LIST_VIEW | AUTO | SPINNER | GRID,
                    ) => Field::View,
                    (false, "Landroid/net/Uri;") if screen => Field::ArchiveUri,
                    (false, sensors::MANAGER) if screen => Field::SensorManager,
                    (false, sensors::SENSOR) if screen => Field::Sensor,
                    (false, haptics::EFFECT) if screen => Field::VibrationEffect,
                    (false, ty) if screen && haptics::kind(ty).is_some() => {
                        Field::Haptic(haptics::kind(ty).ok_or(Bad)?)
                    }
                    (false, preferences::STORE) => Field::Preferences,
                    (false, STRING | CHAR_SEQUENCE) => Field::String,
                    _ => return Err(Error::Framework),
                };
                if base {
                    // Only ordinary mutable instance fields. No static,
                    // final, volatile, service or callback references.
                    if !matches!(access, 0 | 1 | 2 | 4)
                        || !matches!(kind, Field::Int | Field::View | Field::String)
                    {
                        return Err(Error::Framework);
                    }
                    symbols.base_fields.insert(key, access);
                }
                if ids {
                    let Field::Static(value) = kind else {
                        return Err(Bad);
                    };
                    slots.push((key, value));
                } else if encoded_ids {
                    let Field::Static(value) = kind else {
                        return Err(Bad);
                    };
                    resource_ids::validate(value)?;
                    symbols.resource_ids.push(key);
                }
                member.kind = Some(kind);
            }
        }
        let mut decoded = false;
        for (direct_method, count) in [(true, direct), (false, virtuals)] {
            let mut index = 0usize;
            for _ in 0..count {
                index = index.checked_add(d.leb(&mut at)?).ok_or(Bad)?;
                let access = d.leb(&mut at)?;
                let code = d.leb(&mut at)?;
                let method = methods.get(index).ok_or(Bad)?;
                if instance.is_some() {
                    instances::declaration(
                        string(method.name)?,
                        &unit.protos[method.signature].descriptor,
                        direct_method,
                        access,
                    )?;
                }
                // The only active use of a settings holder is sget. A
                // constructor or invokestatic cannot skip initialization.
                if let Some(holder) = symbols.data.get(&owner) {
                    let method_name = string(method.name)?;
                    if !direct_method || (if index == holder.init {
                        access != 0x10008 || method_name != "<clinit>" ||
                            unit.protos[method.signature].descriptor != "()V"
                    } else {
                        if method_name == "<init>" {
                            access != 0x10002 || unit.protos[method.signature].descriptor != "()V"
                        } else {
                            access & 8 == 0 || method_name.starts_with('<')
                        }
                    }) {
                        return Err(Error::Framework);
                    }
                }
                if let Some(clinit) = settings {
                    let expected = if clinit == index {
                        access == 0x10008 && string(method.name)? == "<clinit>"
                    } else {
                        matches!(access, 0x10001 | 0x10002) && string(method.name)? == "<init>"
                    };
                    if !direct_method
                        || !expected
                        || unit.protos[method.signature].descriptor != "()V"
                    {
                        return Err(Error::Framework);
                    }
                }
                if method.class != owner
                    || access & 0x520 != 0
                    || code == 0
                    || (listener
                        && !symbols.listeners[&owner].method(
                            string(method.name)?,
                            direct_method,
                            access,
                        ))
                    || (base && access & 0x10 != 0)
                    || (needs_public && !matches!(access & 7, 1 | 4))
                    || (base
                        && if direct_method {
                            !matches!(access & 15, 0 | 1 | 4) || string(method.name)? != "<init>"
                        } else {
                            !matches!(access & 15, 1 | 4) || string(method.name)? != "onCreate"
                        })
                    || (application
                        && !hierarchy.application.allows_method(
                            name,
                            string(method.name)?,
                            direct_method,
                            access,
                        ))
                    || (!screen
                        && !base
                        && !application
                        && !client
                        && !listener
                        && instance.is_none()
                        && access & 8 == 0
                        && string(method.name)? != "<init>")
                {
                    return Err(Error::Framework);
                }
                d.data(code, 4)?;
                if ids && string(method.name)? == "<clinit>" {
                    if decoded
                        || access != 0x10008
                        || unit.protos[method.signature].descriptor != "()V"
                    {
                        return Err(Error::Framework);
                    }
                    resource_ids::decode(d, code, supplied, &mut slots)?;
                    for &(index, value) in &slots {
                        fields[index].kind = Some(Field::Static(value));
                        symbols.resource_ids.push(index);
                    }
                    symbols.resource_inits.insert(index);
                    decoded = true;
                } else if resource_only || settings.is_some_and(|init| init != index)
                    || (symbols.data.contains_key(&owner) && string(method.name)? == "<init>")
                {
                    // D8 may retain the generated, empty constructor.
                    // Require exactly Object.<init>(this), return-void.
                    if string(method.name)? != "<init>"
                        || (ids && access != 0x10001)
                        || (encoded_ids && (!matches!(access, 0x10001 | 0x10002)
                            || unit.protos[method.signature].descriptor != "()V"))
                        || access & 8 != 0
                        || d.u16(code)? != 1
                        || d.u16(code + 2)? != 1
                        || d.u16(code + 6)? != 0
                        || d.word(code + 12)? != 4
                        || d.u16(code + 16)? != 0x1070
                        || d.u16(code + 20)? != 0
                        || d.u16(code + 22)? != 0x000e
                    {
                        return Err(Error::Framework);
                    }
                    let target = methods.get(d.u16(code + 18)?).ok_or(Bad)?;
                    if class(target.class)? != "Ljava/lang/Object;"
                        || string(target.name)? != "<init>"
                        || target.signature != method.signature
                    {
                        return Err(Error::Framework);
                    }
                }
                // An Application may dispatch to an ordinary static helper.
                // No screen, callback, generated resource or base is eligible.
                let bootstrap = if direct_method && helper && !symbols.data.contains_key(&owner) {
                    application::Scope::helper(
                        name,
                        flags,
                        string(method.name)?,
                        access,
                        &unit.protos[method.signature],
                        abstract_holder,
                    )
                } else {
                    None
                };
                if symbols
                    .bodies
                    .insert(
                        index,
                        Body {
                            code,
                            access,
                            bootstrap,
                        },
                    )
                    .is_some()
                {
                    return Err(Bad);
                }
            }
        }
        if ids && !decoded {
            return Err(Error::Framework);
        }
    }
    if symbols
        .settings
        .is_some_and(|id| !symbols.bodies.contains_key(&id))
    {
        return Err(Error::Framework);
    }
    for holder in symbols.data.values() {
        if holder.fields.is_empty() || !symbols.bodies.contains_key(&holder.init) {
            return Err(Error::Framework);
        }
    }
    symbols.field_owners = fields.iter().map(|m| m.class).collect();
    // References without local declarations must resolve to a checked
    // base instance field or external resource ID before decoding code.
    symbols.fields = fields.into_iter().map(|m| m.kind).collect();
    Ok(symbols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_fields_require_a_mutable_static_declaration_and_null_initializer() {
        for access in [8, 9, 10, 12] {
            for initial in [None, Some(0x1e)] {
                assert_eq!(context_field(access, initial), Ok(Field::AppContext));
            }
        }
        for access in [1, 11, 0x19, 0x49, 0x409, 0x1009] {
            assert_eq!(context_field(access, None), Err(Error::Framework));
        }
        for tag in [0, 4, 0x17, 0x1f, 0x3e] {
            assert_eq!(context_field(9, Some(tag)), Err(Error::Framework));
        }
    }

    #[test]
    fn only_the_declared_resource_namespace_can_supply_generated_ids() {
        let root = "Ldev/orbita/app/R";
        assert!(resource_class("Ldev/orbita/app/R;", root));
        assert!(resource_class("Ldev/orbita/app/R$string;", root));
        for class in [
            "Ldev/orbita/app/R$;",
            "Ldev/orbita/app/R$layout/id;",
            "Ldev/orbita/app/Receiver;",
            "Ldev/orbita/other/R;",
        ] {
            assert!(!resource_class(class, root));
        }
        assert!(!resource_class("Landroid/widget/R;", "Landroid/widget/R"));
        assert!(!resource_class("Ljava/lang/R;", "Ljava/lang/R"));
    }

    #[test]
    fn encoded_integral_fields_use_checked_lengths_and_signed_widths() {
        for (bytes, n) in [
            (&[4, 255][..], -1),
            (&[36, 20, 128][..], -32748),
            (&[68, 3, 1, 1][..], 65795),
            (&[100, 2, 0, 5, 127][..], 0x7f050002),
        ] {
            let mut p = 0;
            assert_eq!(integer(&File(bytes), &mut p).unwrap(), n);
            assert_eq!(p, bytes.len());
            for size in 0..bytes.len() {
                assert!(integer(&File(&bytes[..size]), &mut 0).is_err());
            }
        }
        assert!(integer(&File(&[132, 0, 0, 0, 0, 0]), &mut 0).is_err());
        assert!(integer(&File(&[23, 0]), &mut 0).is_err());
    }

    #[test]
    fn immutable_long_constants_require_signed_width_and_the_long_tag() {
        for (bytes, value) in [
            (&[6, 0xff][..], -1),
            (&[0x26, 0xe8, 3][..], 1000),
            (&[0x46, 0, 0, 0x80][..], -8_388_608),
            (&[0xe6, 0, 0, 0, 0, 0, 0, 0, 0x80][..], i64::MIN),
            (&[0xe6, 255, 255, 255, 255, 255, 255, 255, 127][..], i64::MAX),
        ] {
            let mut offset = 0;
            assert_eq!(encoded_long(&File(bytes), &mut offset).unwrap(), value);
            assert_eq!(offset, bytes.len());
            for n in 0..bytes.len() {
                assert!(encoded_long(&File(&bytes[..n]), &mut 0).is_err());
            }
        }
        assert!(encoded_long(&File(&[4, 0]), &mut 0).is_err());
    }

    #[test]
    fn encoded_string_fields_only_reference_the_current_dex_pool() {
        let read = |data: &[u8], len| {
            let mut at = 0;
            let id = literal(&File(data), &mut at, len)?;
            Ok::<_, Error>((id, at))
        };
        assert_eq!(read(&[0x17, 0x80], 129), Ok((128, 2)));
        assert_eq!(read(&[0x37, 0x01, 0x02], 514), Ok((513, 3)));
        for data in [
            &[0x37, 3][..],
            &[0x17, 9],
            &[0x04, 1],
            &[0x97, 1, 0, 0, 0, 0],
            &[0x77, 255, 255, 255, 255],
        ] {
            assert!(read(data, 9).is_err());
        }
    }
}
