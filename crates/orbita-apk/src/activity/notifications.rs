//! NotificationManager for the foreground Activity. The checked DEX program
//! never chooses a desktop sender or receives a global notification id.
//! A successful callback publishes values, not pointers to builders. The
//! shell must still revalidate the active installation just before delivery.
use super::*;
use crate::dex::NotificationOp;

pub(crate) const PERMISSION: &str = "android.permission.POST_NOTIFICATIONS";
const CHANNEL_LIMIT: usize = 8;
const LOCAL_LIMIT: usize = 24;
const CHANGE_LIMIT: usize = 8;

/// App-local notification identity. The host adds the trusted installation
/// and user session. A null tag and an empty tag are distinct Android keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationKey {
    /// Optional opaque application tag. Never a path, command or URL.
    pub tag: Option<Arc<str>>,
    /// Any signed int supplied by the Android application.
    pub id: i32,
}

/// Frozen explicit destination. No image offset, number, URI or package
/// name provided by an app can be converted into one of these handles.
#[derive(Clone, Debug)]
pub struct NotificationAction {
    owner: Arc<()>,
    target: usize,
    request: i32,
}

impl PartialEq for NotificationAction {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.request == other.request
            && self.target == other.target
    }
}

impl Eq for NotificationAction {}

/// Committed, bounded notification changes from the same foreground screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationChange {
    /// Show one message or update the existing entry for this installation.
    Post {
        /// Per-application key.
        key: NotificationKey,
        /// Plain text from the application, distinct from sender identity.
        title: Arc<str>,
        /// Optional message, without markup or actions.
        body: Arc<str>,
        /// Low-importance channels should only update history.
        silent: bool,
        /// Remove this entry when its active window receives focus via a tap.
        auto_cancel: bool,
        /// An immutable local Activity destination, valid only in the
        /// foreground instance which created this notification.
        action: Option<NotificationAction>,
    },
    /// Remove this installation's exact tag and id.
    Cancel(NotificationKey),
    /// Remove this installation's notifications only.
    CancelAll,
}

#[derive(Clone)]
struct Channel {
    id: Arc<str>,
    importance: i32,
}

#[derive(Clone)]
struct Builder {
    channel: Arc<str>,
    icon: bool,
    title: Option<Arc<str>>,
    body: Option<Arc<str>>,
    auto_cancel: bool,
    action: Option<NotificationAction>,
}

enum Local {
    Channel(Option<Channel>),
    Builder(Option<Builder>),
    Built(Builder),
    Pending(NotificationAction),
}

#[derive(Default)]
pub(super) struct Drafts(Vec<Local>);

impl Drafts {
    fn push(&mut self, item: Local) -> Result<Value> {
        if self.0.len() == LOCAL_LIMIT {
            return Err(Error::Budget);
        }
        let slot = self.0.len() as u8;
        self.0.push(item);
        Ok(Value::Notification(slot))
    }

    pub(super) fn channel(&mut self) -> Result<Value> {
        self.push(Local::Channel(None))
    }

    pub(super) fn builder(&mut self) -> Result<Value> {
        self.push(Local::Builder(None))
    }

    fn item(&mut self, slot: u8) -> Result<&mut Local> {
        self.0.get_mut(usize::from(slot)).ok_or(Bad)
    }

    fn editing(&mut self, slot: u8) -> Result<&mut Builder> {
        match self.item(slot)? {
            Local::Builder(Some(builder)) => Ok(builder),
            _ => Err(Bad),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Delivery {
    pub(super) prompt: Option<u16>,
    pub(super) granted: bool,
    channels: Vec<Channel>,
    owner: Option<Arc<()>>,
    outbox: Vec<NotificationChange>,
}

impl Delivery {
    pub(super) fn revoke(&mut self) {
        self.prompt = None;
        self.granted = false;
        self.outbox.clear();
    }

    pub(super) fn leave(&mut self) {
        self.revoke();
        self.owner = None;
    }

    fn register(&mut self, channel: &Channel) -> Result<()> {
        // The first importance cannot be elevated by re-registering a name.
        if self.channels.iter().any(|old| old.id == channel.id) {
            return Ok(());
        }
        if self.channels.len() == CHANNEL_LIMIT {
            return Err(Error::Budget);
        }
        self.channels.push(channel.clone());
        Ok(())
    }

    fn enqueue(&mut self, change: NotificationChange) -> Result<()> {
        use NotificationChange::*;
        // Commit a callback atomically. A post cancelled in the same
        // callback must not briefly flash a banner or play a sound.
        match &change {
            CancelAll => self.outbox.clear(),
            Post { key, .. } | Cancel(key) => self.outbox.retain(|old| match old {
                Post { key: prior, .. } | Cancel(prior) => prior != key,
                CancelAll => true,
            }),
        }
        if self.outbox.len() >= CHANGE_LIMIT {
            return Err(Error::Budget);
        }
        self.outbox.push(change);
        Ok(())
    }
}

impl Activity {
    /// The outstanding POST_NOTIFICATIONS request code, if any.
    pub fn notification_request(&self) -> Option<u16> {
        self.state.notices.prompt
    }

    /// Whether the current manifest requests POST_NOTIFICATIONS. A
    /// declaration alone never grants access.
    pub fn notifications_declared(&self) -> bool {
        self.program.notices_declared
    }

    /// Whether the current foreground Activity holds a temporary grant.
    pub fn notifications_enabled(&self) -> bool {
        !self.closed && self.notifications_declared() && self.state.notices.granted
    }

    /// Answer only a live permission request. A rejected callback cannot
    /// commit a grant, edits, or messages from a partially executed method.
    pub fn notification_permission(&mut self, granted: bool) -> Result<()> {
        let code = self.notification_request().ok_or(Bad)?;
        // Unlike a temporary loss of focus, explicit refusal invalidates
        // earlier tap capabilities from this live instance as well.
        if granted {
            self.revoke_notifications();
        } else {
            self.disable_notifications();
        }
        if self.closed || (granted && !self.notifications_declared()) {
            return Err(Bad);
        }
        let mut state = self.state.clone();
        state.notices.granted = granted;
        let callback = state.screen.permission_result.ok_or(Bad)?;
        let args = [
            Value::This,
            Value::Int(i32::from(code)),
            Value::NoticeNames,
            Value::GrantResults(granted),
        ];
        // The permission button is not an app tap and grants no unrelated
        // authority such as opening a URL or a camera permission dialog.
        state.event(&self.program, callback, &args)?;
        self.publish(state)
    }

    /// Drop pending actions, dialog and grant on blur, lock or reassignment.
    pub fn revoke_notifications(&mut self) {
        self.state.notices.revoke();
    }

    /// Invalidate pending taps and the grant after a policy change.
    pub fn disable_notifications(&mut self) {
        self.state.notices.leave();
    }

    /// Check the exact live owner, not just a matching class index. A
    /// notification cannot replace a foreground system permission prompt.
    pub fn accepts_notification(&self, action: &NotificationAction) -> bool {
        let s = &self.state;
        !self.closed
            && s.pending.is_none()
            && !s.intent.incoming_text
            && s.camera.pending.is_none()
            && s.media.is_none()
            && s.notices.prompt.is_none()
            && s.web.confirming.is_none()
            && s.notices
                .owner
                .as_ref()
                .is_some_and(|owner| Arc::ptr_eq(owner, &action.owner))
            && self.program.screens.contains_key(&action.target)
    }

    /// Execute an authenticated tap via the same transactional lifecycle
    /// and depth budget as an in-app startActivity. No external dispatch.
    pub fn open_notification(&mut self, action: &NotificationAction) -> Result<()> {
        if !self.accepts_notification(action) {
            return Err(Error::Changed);
        }
        let mut state = self.state.clone();
        state.pending = Some(intents::Action::Start(intents::Intent::new(action.target)));
        self.publish(state)
    }

    /// Consume the current screen's queue once after a committed event.
    /// The shell rechecks the installation and grant before displaying data.
    pub fn take_notification_changes(&mut self) -> Vec<NotificationChange> {
        core::mem::take(&mut self.state.notices.outbox)
    }
}

fn safe(text: &str, max: usize, lines: bool) -> bool {
    text.len() <= max
        && text.chars().all(|c| {
            (lines && c == '\n') || (!c.is_control()
                && !matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
}

impl State {
    pub(super) fn notification_prompt(&mut self, b: &mut Budget, code: i32) -> Result<()> {
        if !b.gesture
            || !self.created
            || self.notices.prompt.is_some()
            || self.notices.granted
            || self.screen.permission_result.is_none()
            || self.intent.incoming_text
            || self.pending.is_some()
            || self.camera.pending.is_some()
            || self.media.is_some()
            || !self.web.request.url.is_empty()
        {
            return Err(Bad);
        }
        b.gesture = false;
        self.notices.prompt = Some(u16::try_from(code).map_err(|_| Bad)?);
        Ok(())
    }

    pub(super) fn notification_call(
        &mut self,
        p: &Program,
        op: NotificationOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use NotificationOp::*;
        use Value::{Int, Notification as Handle, NotificationManager as Manager};
        if self.intent.incoming_text
            || b.transfer.is_some()
            || b.configuration.is_some()
            || b.watching
            || b.selected
            || self.web.confirming.is_some()
        {
            return Err(Error::Framework);
        }
        let string = |value: Value, b: &mut Budget, max, lines| -> Result<Arc<str>> {
            let text = value.string_ref(p, self)?;
            b.charge(text.len())?;
            if !safe(&text, max, lines) {
                return Err(Error::Framework);
            }
            Ok(Arc::from(text.as_ref()))
        };
        let key = |tag: Option<Value>, id, b: &mut Budget| -> Result<NotificationKey> {
            let tag = match tag {
                None | Some(Int(0)) => None,
                Some(t) => Some(string(t, b, 128, false)?),
            };
            Ok(NotificationKey { id, tag })
        };
        let response = match (op, args) {
            (Enabled, [Manager]) => Int(i32::from(p.notices_declared && self.notices.granted)),
            (InitChannel, [Handle(slot), id, name, Int(importance)]) => {
                let id = string(*id, b, 128, false)?;
                let name = string(*name, b, 160, false)?;
                if id.trim().is_empty() || name.trim().is_empty() || !(0..=5).contains(importance) {
                    return Err(Error::Framework);
                }
                let Local::Channel(channel @ None) = b.notices.item(*slot)? else {
                    return Err(Bad);
                };
                *channel = Some(Channel {
                    id,
                    importance: *importance,
                });
                return Ok(None);
            }
            (CreateChannel, [Manager, Handle(slot)]) => {
                let Local::Channel(Some(channel)) = b.notices.item(*slot)? else {
                    return Err(Bad);
                };
                self.notices.register(channel)?;
                return Ok(None);
            }
            (ChannelImportance, [Handle(slot)]) => {
                let Local::Channel(Some(channel)) = b.notices.item(*slot)? else {
                    return Err(Bad);
                };
                Int(channel.importance)
            }
            (InitBuilder, [Handle(slot), Value::This | Value::Application, id]) => {
                let channel = string(*id, b, 128, false)?;
                let Local::Builder(builder @ None) = b.notices.item(*slot)? else {
                    return Err(Bad);
                };
                *builder = Some(Builder {
                    channel,
                    icon: false,
                    title: None,
                    body: None,
                    auto_cancel: false,
                    action: None,
                });
                return Ok(None);
            }
            (SmallIcon, [Handle(slot), Int(icon)]) if *icon > 0 => {
                // The shell always draws its trusted application badge. A
                // resource number is never a path or a system icon handle.
                b.notices.editing(*slot)?.icon = true;
                Handle(*slot)
            }
            (AutoCancel, [Handle(slot), Int(value @ (0 | 1))]) => {
                b.notices.editing(*slot)?.auto_cancel = *value != 0;
                Handle(*slot)
            }
            // FLAG_IMMUTABLE only. Do not silently accept requests for a
            // mutable, one-shot, replaced or external PendingIntent.
            (
                GetActivity,
                [
                    Value::This | Value::Application,
                    Int(code),
                    Value::Intent(id),
                    Int(0x0400_0000),
                ],
            ) => {
                let Some(Some(intents::Draft::Local(intent))) = b.intents.get(usize::from(*id))
                else {
                    return Err(Error::Framework);
                };
                let target = intent.plain_target().ok_or(Error::Framework)?;
                if !p.screens.contains_key(&target) || !self.created {
                    return Err(Bad);
                }
                let owner = self
                    .notices
                    .owner
                    .get_or_insert_with(|| Arc::new(()))
                    .clone();
                b.notices.push(Local::Pending(NotificationAction {
                    owner,
                    target,
                    request: *code,
                }))?
            }
            (ContentIntent, [Handle(slot), target]) => {
                let action = match target {
                    Int(0) => None,
                    Handle(at) => {
                        let Local::Pending(action) = b.notices.item(*at)? else {
                            return Err(Bad);
                        };
                        Some(action.clone())
                    }
                    _ => return Err(Bad),
                };
                b.notices.editing(*slot)?.action = action;
                Handle(*slot)
            }
            (Title | Body, [Handle(slot), value]) => {
                let text = if *value == Int(0) {
                    None
                } else if op == Title {
                    Some(string(*value, b, 160, false)?)
                } else {
                    Some(string(*value, b, 1024, true)?)
                };
                let builder = b.notices.editing(*slot)?;
                if op == Title {
                    builder.title = text;
                } else {
                    builder.body = text;
                }
                Handle(*slot)
            }
            (Build, [Handle(slot)]) => {
                let value = b.notices.editing(*slot)?.clone();
                if !value.icon
                    || value
                        .title
                        .as_ref()
                        .is_none_or(|text| text.trim().is_empty())
                {
                    return Err(Bad);
                }
                b.notices.push(Local::Built(value))?
            }
            (Notify, [Manager, Int(id), Handle(slot)])
            | (Notify, [Manager, _, Int(id), Handle(slot)]) => {
                let key = key((args.len() == 4).then(|| args[1]), *id, b)?;
                let Local::Built(message) = b.notices.item(*slot)? else {
                    return Err(Bad);
                };
                if !p.notices_declared || !self.notices.granted {
                    // notify() is void. Denied calls never queue or become
                    // observable later, even if the user subsequently allows.
                    return Ok(None);
                }
                let importance = self
                    .notices
                    .channels
                    .iter()
                    .find(|c| c.id == message.channel)
                    .ok_or(Error::Framework)?
                    .importance;
                if importance > 0 {
                    self.notices.enqueue(NotificationChange::Post {
                        key,
                        title: message.title.clone().ok_or(Bad)?,
                        body: message.body.clone().unwrap_or_else(|| Arc::from("")),
                        silent: importance < 3,
                        auto_cancel: message.auto_cancel,
                        action: message.action.clone(),
                    })?;
                }
                return Ok(None);
            }
            (Cancel, [Manager, Int(id)]) | (Cancel, [Manager, _, Int(id)]) => {
                let key = key((args.len() == 3).then(|| args[1]), *id, b)?;
                self.notices.enqueue(NotificationChange::Cancel(key))?;
                return Ok(None);
            }
            (CancelAll, [Manager]) => {
                self.notices.enqueue(NotificationChange::CancelAll)?;
                return Ok(None);
            }
            _ => return Err(Bad),
        };
        Ok(Some(response))
    }
}

#[cfg(test)]
mod tests;
