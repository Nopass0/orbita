//! A PreferenceFragment is inflated off screen. Handles refer to stable
//! slots, so removing one row can never redirect another handle or tap.
use super::*;
use crate::{PreferenceKind, dex::Access};

enum Kind {
    Category,
    Action,
    Check,
    List { spinner: usize, values: Vec<String> },
}

struct Row {
    key: Option<String>,
    parent: Option<u8>,
    title: usize,
    detail: Option<usize>,
    kind: Kind,
    removed: bool,
}

pub(super) struct Page {
    root: usize,
    rows: Vec<Row>,
}

impl Page {
    fn get(&self, id: u8) -> Result<&Row> {
        self.rows
            .get(usize::from(id))
            .filter(|r| !r.removed)
            .ok_or(Bad)
    }
}

impl Manager {
    pub(super) fn prepared_root(&self, plan: Plan) -> Option<usize> {
        if plan.view.is_some() || !matches!(self.transaction, Transaction::Committed(_)) {
            return None;
        }
        Some(self.settings.as_ref()?.root)
    }

    pub(in crate::activity) fn preference_root(&self) -> Result<usize> {
        if self.phase != Phase::Preferences
            || !matches!(self.transaction, Transaction::Committed(_))
        {
            return Err(Bad);
        }
        Ok(self.settings.as_ref().ok_or(Bad)?.root)
    }
}

impl State {
    fn settings_node(&mut self, kind: Node, label: &str, b: &mut Budget) -> Result<usize> {
        let id = self.objects.len();
        if id >= NODES {
            return Err(Error::Budget);
        }
        let mut object = Object::new(kind);
        object.ready = true;
        b.charge(label.len())?;
        object.text = self.keep_text(label, &mut b.live)?;
        self.objects.push(object);
        Ok(id)
    }

    fn inflate_settings(&mut self, p: &Program, id: u32, b: &mut Budget) -> Result<Page> {
        let screen = p
            .resources
            .settings_screen(id, &p.package_name, &self.preferences)?;
        let root = self.settings_node(Node::Column, "", b)?;
        self.objects[root].detached = true;
        let mut rows = Vec::with_capacity(screen.items().len());
        let mut group = None;
        for (i, entry) in screen.items().iter().enumerate() {
            let category = entry.kind == PreferenceKind::Category;
            let parent = if category {
                group = Some(u8::try_from(i).map_err(|_| Bad)?);
                None
            } else {
                Some(group.ok_or(Bad)?)
            };
            let widget = if matches!(entry.kind, PreferenceKind::CheckBox(_)) {
                Node::CheckBox
            } else {
                Node::Text
            };
            let title = self.settings_node(widget, &entry.title, b)?;
            let detail = entry
                .summary()
                .filter(|s| !s.is_empty() && !entry.follows_selection())
                .map(|s| self.settings_node(Node::Text, s, b))
                .transpose()?;
            let kind = match &entry.kind {
                PreferenceKind::Category => Kind::Category,
                PreferenceKind::Action => Kind::Action,
                PreferenceKind::CheckBox(checked) => {
                    self.objects[title].checked = *checked;
                    Kind::Check
                }
                PreferenceKind::List { entries, selected } => {
                    let spinner = self.settings_node(Node::Spinner, "", b)?;
                    if entries.len() > NODES.saturating_sub(self.objects.len()) {
                        return Err(Error::Budget);
                    }
                    let mut values = Vec::with_capacity(entries.len());
                    for (j, &(label, value)) in entries.iter().enumerate() {
                        if !preferences::plain(value) {
                            return Err(Bad);
                        }
                        let item = self.settings_node(Node::Text, label, b)?;
                        self.objects[item].list_item = Some((spinner, j as u8));
                        if *selected == Some(j) {
                            self.objects[spinner].text = self.objects[item].text;
                            self.objects[item].checked = true;
                        }
                        self.objects[spinner].children.push(item);
                        b.charge(value.len())?;
                        values.push(value.into());
                    }
                    Kind::List { spinner, values }
                }
            };
            rows.push(Row {
                key: entry.key.clone(),
                parent,
                title,
                detail,
                kind,
                removed: false,
            });
        }
        Ok(Page { root, rows })
    }

    fn settings_method(&self, p: &Program, method: usize) -> Result<()> {
        if !self.created
            || !self.attached
            || self.pending.is_some()
            || self.fragments.phase != Phase::Preferences
            || !matches!(self.fragments.transaction, Transaction::Committed(_))
            || !p
                .fragment
                .is_some_and(|f| f.view.is_none() && f.create == Some(method))
        {
            return Err(Bad);
        }
        Ok(())
    }

    pub(in crate::activity) fn category_cast(
        &self,
        p: &Program,
        method: usize,
        v: Value,
    ) -> Result<()> {
        self.settings_method(p, method)?;
        let page = self.fragments.settings.as_ref().ok_or(Bad)?;
        match v {
            Value::Int(0) => Ok(()),
            Value::Preference(i) if matches!(page.get(i)?.kind, Kind::Category) => Ok(()),
            _ => Err(Bad),
        }
    }

    pub(in crate::activity) fn settings_call(
        &mut self,
        p: &Program,
        method: usize,
        op: FragmentOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use FragmentOp::*;
        use Value::{Fragment, Int, Preference};
        self.settings_method(p, method)?;
        if b.transfer.is_some() || b.selected || b.watching || b.gesture {
            return Err(Bad);
        }
        if let (AddPreferences, [Fragment, Int(id)]) = (op, args) {
            if self.fragments.settings.is_some() {
                return Err(Bad);
            }
            self.fragments.settings = Some(Arc::new(self.inflate_settings(p, *id as u32, b)?));
            return Ok(None);
        }
        let page = self.fragments.settings.as_ref().ok_or(Bad)?;
        match (op, args) {
            (FindPreference, [Fragment, key]) => {
                let key = self.name(p, *key, b)?;
                let found = page
                    .rows
                    .iter()
                    .position(|r| !r.removed && r.key.as_deref() == Some(&key));
                Ok(Some(found.map_or(Int(0), |i| Preference(i as u8))))
            }
            (RemovePreference, [Preference(group), Preference(child)]) => {
                if !matches!(page.get(*group)?.kind, Kind::Category) {
                    return Err(Bad);
                }
                let row = &mut Arc::get_mut(self.fragments.settings.as_mut().ok_or(Bad)?)
                    .ok_or(Bad)?
                    .rows;
                let child = row.get_mut(usize::from(*child)).ok_or(Bad)?;
                let remove = !child.removed && child.parent == Some(*group);
                child.removed |= remove;
                Ok(Some(Int(i32::from(remove))))
            }
            (SetPreferenceClick, [Preference(index), Value::Listener(listener)]) => {
                let row = page.get(*index)?;
                if !matches!(row.kind, Kind::Action) || self.objects[row.title].listener.is_some() {
                    return Err(Bad);
                }
                let handler = b.preference_handler(p, self, page.root, *listener)?;
                self.objects[row.title].listener = Some(handler);
                Ok(None)
            }
            (SetSummary, [Preference(index), text]) => {
                let row = page.get(*index)?;
                if !matches!(row.kind, Kind::Action)
                    || !text.matches(Field::String)
                    || *text == Int(0)
                {
                    return Err(Bad);
                }
                let value = text.text(p, self)?;
                if !crate::xml::visible(&value, 512) {
                    return Err(Bad);
                }
                let detail = if let Some(id) = row.detail {
                    b.charge(value.len())?;
                    self.objects[id].text = self.keep_text(&value, &mut b.live)?;
                    id
                } else {
                    self.settings_node(Node::Text, &value, b)?
                };
                Arc::get_mut(self.fragments.settings.as_mut().ok_or(Bad)?)
                    .ok_or(Bad)?
                    .rows[usize::from(*index)]
                .detail = Some(detail);
                Ok(None)
            }
            _ => Err(Bad),
        }
    }

    pub(super) fn settings_root(&mut self) -> Result<usize> {
        let page = self.fragments.settings.as_ref().ok_or(Bad)?;
        let root = self.objects.get(page.root).ok_or(Bad)?;
        if !root.detached || !root.children.is_empty() || root.kind != Node::Column {
            return Err(Bad);
        }
        for row in page.rows.iter().filter(|r| !r.removed) {
            // The summary and title are two views of the same setting.
            if let Some(detail) = row.detail {
                self.objects[detail].listener = self.objects[row.title].listener.clone();
            }
            let children = &mut self.objects[page.root].children;
            children.push(row.title);
            children.extend(row.detail);
            if let Kind::List { spinner, .. } = row.kind {
                children.push(spinner);
            }
        }
        Ok(page.root)
    }

    pub(in crate::activity) fn preference_row(&self, root: usize, target: usize) -> Result<u8> {
        let page = self.fragments.settings.as_ref().ok_or(Bad)?;
        if page.root != root
            || !self.object(target)?.enabled
            || self.object(target)?.kind != Node::Text
        {
            return Err(Bad);
        }
        let id = page
            .rows
            .iter()
            .position(|row| {
                !row.removed
                    && matches!(row.kind, Kind::Action)
                    && (row.title == target || row.detail == Some(target))
            })
            .ok_or(Bad)?;
        u8::try_from(id).map_err(|_| Bad)
    }

    pub(in crate::activity) fn preference_start(
        &mut self,
        p: &Program,
        method: usize,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<()> {
        let [Value::Fragment, Value::Intent(id)] = args else {
            return Err(Bad);
        };
        if !self.attached
            || self.fragments.settings.is_none()
            || !p.fragment.is_some_and(|page| page.view.is_none())
            || self.intent.incoming_text
            || !self.web.request.url.is_empty()
            || b.archive.is_some()
            || !b.fragment_click(p, self, method, crate::dex::ListenerKind::Preference)
            || !matches!(b.intents.get(usize::from(*id)),
                Some(Some(intents::Draft::Web {
                    view: true,
                    data: Some(url),
                    scope: intents::WebScope::Plain,
                })) if preference_link(url))
        {
            return Err(Bad);
        }
        // Delegate to the same host launch service. It consumes the tap
        // exactly once, and publishes only a request for separate consent.
        self.start_intent(p, *id, b)
    }

    // Invoked on the unpublished event snapshot, after a visible checkbox
    // or picker row changes. The normal private-store editor owns the write.
    pub(in crate::activity) fn save_setting(
        &mut self,
        p: &Program,
        target: usize,
        b: &mut Budget,
    ) -> Result<()> {
        let Some(page) = self.fragments.settings.as_ref() else {
            return Ok(());
        };
        if !b.has_foreground_gesture()
            || !self.created
            || !self.attached
            || !self.fragments.mounted(page.root)
            || self.display_root()? != page.root
            || !p.persistent
            || !p.fragment.is_some_and(|f| f.view.is_none())
            || self.fragments.phase != Phase::Ready
            || self.pending.is_some()
            || self.preference_listeners.iter().any(|&set| set)
        {
            return Err(Bad);
        }
        let current = self.object(target)?;
        if !current.enabled {
            return Err(Bad);
        }
        if current.listener.is_some() {
            self.preference_row(page.root, target)?;
            return Ok(());
        }
        let mut change = None;
        for row in page.rows.iter().filter(|r| !r.removed) {
            let value = match (&row.kind, current.list_item) {
                (Kind::Check, None) if row.title == target && current.kind == Node::CheckBox => {
                    preferences::Scalar::Flag(current.checked)
                }
                (Kind::List { spinner, values }, Some((owner, index)))
                    if *spinner == owner
                        && current.checked
                        && self.object(owner)?.children.get(usize::from(index))
                            == Some(&target) =>
                {
                    preferences::Scalar::Text(values.get(usize::from(index)).ok_or(Bad)?.clone())
                }
                _ => continue,
            };
            change = Some((row.key.clone().ok_or(Bad)?, value));
            break;
        }
        let (key, value) = change.ok_or(Bad)?;
        let key = self.keep_text(&key, &mut b.live)?;
        let (put, value) = match value {
            preferences::Scalar::Flag(v) => (Access::PutFlag, Value::Int(i32::from(v))),
            preferences::Scalar::Text(t) => (Access::PutText, self.keep_text(&t, &mut b.live)?),
            _ => return Err(Bad),
        };
        let store = self
            .preference(p, Access::DefaultStore, &[Value::This], b)?
            .ok_or(Bad)?;
        let edit = self.preference(p, Access::Edit, &[store], b)?.ok_or(Bad)?;
        self.preference(p, put, &[edit, key, value], b)?;
        self.preference(p, Access::Apply, &[edit], b)?;
        Ok(())
    }
}
