//! One picker grant, one full-install session, one foreground handoff.
//!
//! The trusted picker already owns an immutable verified archive. Compare
//! each chunk in order against that snapshot. No temporary file, second
//! APK buffer, arbitrary destination or writable handle survives the event.
use super::*;
use crate::dex::{FileOp, InstallOp};

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub(super) enum Ref {
    Manager,
    Params,
    Session,
    Output,
    Pending,
    StatusSender,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Step {
    #[default]
    Empty,
    Allocated,
    Params,
    Created,
    Writing,
    Stream,
    Sealed,
    Ready,
    Reopened,
    Submitted,
    Closed,
}

#[derive(Default)]
pub(super) struct Draft {
    step: Step,
    written: usize,
    read_credit: usize,
    status: Option<Ref>,
}

#[derive(Clone, Default)]
pub(super) struct Tickets {
    last: i32,
    pub(super) staged: Option<i32>,
}

fn source(b: &Budget) -> Result<&[u8]> {
    if !b.selected
        || b.archive.is_none()
        || b.watching
        || b.phase.is_some()
        || b.recreating.is_some()
        || b.configuration.is_some()
    {
        return Err(Bad);
    }
    b.transfer
        .as_ref()
        .and_then(drops::Grant::archive_bytes)
        .ok_or(Bad)
}

impl Draft {
    pub(super) fn allocate(&mut self) -> Result<Value> {
        if self.step != Step::Empty {
            return Err(Bad);
        }
        self.step = Step::Allocated;
        Ok(Value::Install(Ref::Params))
    }

    pub(super) fn for_output(&self, op: FileOp, args: &[Value]) -> bool {
        self.step == Step::Stream
            && matches!(args.first(), Some(Value::Install(Ref::Output)))
            && matches!(
                op,
                FileOp::Write | FileOp::WriteBlock | FileOp::Flush | FileOp::CloseOutput
            )
    }

    pub(super) fn may_address(&self) -> bool {
        self.step == Step::Reopened && self.status.is_none()
    }
}

impl Budget {
    // An APK can be larger than the event's text allowance. A session
    // may stream the immutable source once, with room for a short last
    // block and an EOF read. Allocation and instruction limits still apply.
    pub(super) fn input_block(
        &mut self,
        args: &[Value],
    ) -> Result<(usize, core::ops::Range<usize>)> {
        if self.install.step != Step::Stream {
            return self.block(args);
        }
        source(self)?;
        let block = self.checked_block(args)?;
        self.install.read_credit = self
            .install
            .read_credit
            .checked_sub(block.1.len())
            .ok_or(Error::Budget)?;
        Ok(block)
    }

    pub(super) fn session_output(&mut self, op: FileOp, args: &[Value]) -> Result<()> {
        if !self.install.for_output(op, args) {
            return Err(Bad);
        }
        let pos = self.install.written;
        match (op, args) {
            (FileOp::Write, [_, Value::Int(word)]) => {
                if source(self)?.get(pos) != Some(&(*word as u8)) {
                    return Err(Bad);
                }
                self.install.written += 1;
            }
            (FileOp::WriteBlock, [_, tail @ ..]) => {
                // Only the exact next range succeeds. No more than the
                // selected file can be written, even across many calls.
                let (slot, slice) = self.checked_block(tail)?;
                let end = pos.checked_add(slice.len()).ok_or(Bad)?;
                let chunk = self.bytes.get(slot).and_then(|v| v.get(slice)).ok_or(Bad)?;
                if source(self)?.get(pos..end) != Some(chunk) {
                    return Err(Bad);
                }
                self.install.written = end;
            }
            (FileOp::Flush, [_]) => {}
            (FileOp::CloseOutput, [_]) if pos == source(self)?.len() => {
                self.install.step = Step::Sealed;
            }
            _ => return Err(Bad),
        }
        Ok(())
    }
}

impl State {
    pub(super) fn session_write(
        &mut self,
        p: &Program,
        b: &mut Budget,
        frame: &Frame,
        first: u8,
    ) -> Result<Value> {
        if !p.install_declared
            || first.checked_add(5).is_none()
            || b.install.step != Step::Writing
            || frame.get(first)? != Value::Install(Ref::Session)
            || frame.get(first + 1)?.string_ref(p, self)? != "base.apk"
            || frame.long(first + 2)? != 0
        {
            return Err(Bad);
        }
        let length = frame.long(first + 4)?;
        let available = source(b)?.len();
        if available == 0 || (length != -1 && usize::try_from(length).ok() != Some(available)) {
            return Err(Bad);
        }
        b.install.read_credit = available.checked_add(2 * bytes::MAX_LEN).ok_or(Bad)?;
        b.install.step = Step::Stream;
        Ok(Value::Install(Ref::Output))
    }

    pub(super) fn install_call(
        &mut self,
        p: &Program,
        op: InstallOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use InstallOp::*;
        use Ref::*;
        use Value::{Install, Int};
        let step = b.install.step;
        // Closing a submitted session is the sole operation allowed after
        // commit. It cannot replace the approved source or request a second UI.
        if step == Step::Submitted && op == Close && args == [Install(Session)] {
            b.install.step = Step::Closed;
            return Ok(None);
        }
        if !p.install_declared
            || !self.created
            || !self.resumed
            || self.intent.incoming_text
            || self.pending.is_some()
            || self.media.is_some()
            || self.camera.pending.is_some()
            || !self.web.request.url.is_empty()
            || !(b.has_foreground_gesture() || source(b).is_ok())
        {
            return Err(Error::Framework);
        }
        let foreground = b.has_foreground_gesture();
        match (op, args) {
            (Installer, [Value::PackageManager]) => return Ok(Some(Install(Manager))),
            (Init, [Install(Params), Int(1)]) if step == Step::Allocated && !foreground => {
                b.install.step = Step::Params;
            }
            (Name, [Install(Params), label]) if step == Step::Params => {
                let expected = b.archive.as_ref().ok_or(Bad)?.identifier();
                if label.string_ref(p, self)? != expected {
                    return Err(Bad);
                }
            }
            // USER_ACTION_NOT_REQUIRED (2) is a preference only. Orbita
            // always requires its own independent installation confirmation.
            (RequireAction, [Install(Params), Int(0..=2)]) if step == Step::Params => {}
            (Create, [Install(Manager), Install(Params)])
                if step == Step::Params && !foreground =>
            {
                if self.tickets.staged.is_some() {
                    return Err(Bad);
                }
                let id = self.tickets.last.checked_add(1).ok_or(Error::Budget)?;
                self.tickets.last = id;
                b.install.step = Step::Created;
                return Ok(Some(Int(id)));
            }
            (Open, [Install(Manager), Int(id)]) => {
                b.install.step = if !foreground && step == Step::Created && *id == self.tickets.last
                {
                    Step::Writing
                } else if foreground && step == Step::Empty && self.tickets.staged == Some(*id) {
                    Step::Reopened
                } else {
                    return Err(Bad);
                };
                return Ok(Some(Install(Session)));
            }
            (Sync, [Install(Session), Install(Output)]) if step == Step::Stream => {
                source(b)?;
            }
            (Close, [Install(Session)]) if step == Step::Sealed => {
                if b.install.written != source(b)?.len() || self.tickets.last <= 0 {
                    return Err(Bad);
                }
                self.tickets.staged = Some(self.tickets.last);
                b.install.step = Step::Ready;
            }
            (Close, [Install(Session)]) if step == Step::Reopened => {
                b.install.step = Step::Closed;
            }
            (Abandon, [Install(Manager), Int(id)])
                if foreground && step == Step::Empty && self.tickets.staged == Some(*id) =>
            {
                self.tickets.staged = None;
                b.install.step = Step::Closed;
            }
            (Broadcast, [Value::This, Int(_), Value::Intent(i), Int(flags)])
                if foreground && b.install.may_address() =>
            {
                // A status intent is local to the package and this call.
                // It cannot be delivered as a notification or used to launch
                // a component. No system status is generated by DEX.
                if !matches!(b.launch_target(*i)?, intents::Draft::InstallStatus(true))
                    || *flags & !0x1a00_0000 != 0
                {
                    return Err(Bad);
                }
                b.install.status = Some(Pending);
                return Ok(Some(Install(Pending)));
            }
            (Sender, [Install(Pending)])
                if foreground && step == Step::Reopened && b.install.status == Some(Pending) =>
            {
                b.install.status = Some(StatusSender);
                return Ok(Some(Install(StatusSender)));
            }
            (Commit, [Install(Session), Install(StatusSender)])
                if foreground
                    && step == Step::Reopened
                    && b.install.status == Some(StatusSender)
                    && self.tickets.staged.is_some() =>
            {
                self.pending = Some(intents::Action::ReviewArchive);
                b.install.step = Step::Submitted;
            }
            _ => return Err(Bad),
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    use InstallOp::*;
    use Ref::*;
    use Value::{Install, Int};

    const COURIER: &[u8] = include_bytes!("../../tests/courier/Courier.apk");
    const PACKAGE: &[u8] = include_bytes!("../../tests/counter/Counter.apk");

    fn launch() -> Activity {
        Package::inspect(COURIER.to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    fn selected(app: &Activity, data: Arc<Vec<u8>>) -> Budget {
        let selected = Package::inspect(PACKAGE.to_vec()).unwrap();
        let mut b = Budget::new(&app.state).unwrap();
        b.selected = true;
        b.archive = Some(Arc::new(
            VisiblePackage::from_info(selected.info()).unwrap(),
        ));
        b.transfer = Some(drops::Grant::archive(data).unwrap());
        b
    }

    #[test]
    fn source_scope_and_canonical_base_name_are_checked_before_writing() {
        let mut app = launch();
        let mut b = selected(&app, Arc::new(PACKAGE.to_vec()));
        let p = &mut app.program;
        let state = &mut app.state;
        let params = b.install.allocate().unwrap();
        assert!(b.install.allocate().is_err());
        assert_eq!(
            state.install_call(p, Init, &[params, Int(2)], &mut b),
            Err(Bad)
        );
        p.install_declared = false;
        assert_eq!(
            state.install_call(p, Init, &[params, Int(1)], &mut b),
            Err(Error::Framework)
        );
        p.install_declared = true;
        state
            .install_call(p, Init, &[params, Int(1)], &mut b)
            .unwrap();
        assert!(
            state
                .install_call(p, Name, &[params, Value::PackageName], &mut b)
                .is_err()
        );
        state
            .install_call(p, RequireAction, &[params, Int(2)], &mut b)
            .unwrap();
        assert_eq!(
            state.install_call(p, Create, &[Install(Manager), params], &mut b),
            Ok(Some(Int(1)))
        );
        assert!(
            state
                .install_call(p, Open, &[Install(Manager), Int(2)], &mut b)
                .is_err()
        );
        state
            .install_call(p, Open, &[Install(Manager), Int(1)], &mut b)
            .unwrap();
        let mut f = Frame::new(
            p,
            state.screen.activity_result.unwrap(),
            &[Value::This, Int(17), Int(-1), Value::Selection],
        )
        .unwrap();
        f.put(0, Install(Session));
        for (name, pos, size) in [
            ("../base.apk", 0, -1),
            ("base.apk", 1, -1),
            ("base.apk", -1, -1),
            ("base.apk", 0, -2),
            ("base.apk", 0, PACKAGE.len() as i64 + 1),
            ("base.apk", 0, (1_i64 << 32) + PACKAGE.len() as i64),
        ] {
            f.put(1, Value::Platform(name));
            f.put_long(2, pos).unwrap();
            f.put_long(4, size).unwrap();
            assert!(state.session_write(p, &mut b, &f, 0).is_err());
        }
        f.put_long(4, PACKAGE.len() as i64).unwrap();
        assert!(state.session_write(p, &mut b, &f, 255).is_err());
        assert_eq!(state.session_write(p, &mut b, &f, 0), Ok(Install(Output)));
        assert!(state.session_write(p, &mut b, &f, 0).is_err());
        assert!(
            state
                .install_call(p, Close, &[Install(Session)], &mut b)
                .is_err()
        );
        assert!(
            state
                .install_call(
                    p,
                    Commit,
                    &[Install(Session), Install(StatusSender)],
                    &mut b
                )
                .is_err()
        );
        assert!(state.pending.is_none() && state.tickets.staged.is_none());
    }

    #[test]
    fn short_changed_extra_and_revoked_writes_cannot_be_sealed() {
        let app = launch();
        let mut b = selected(&app, Arc::new(vec![3, 7, 255, 8]));
        b.install.step = Step::Stream;
        let out = Install(Output);
        let block = b.new_bytes(Int(4)).unwrap();
        let write = FileOp::WriteBlock;
        let close = FileOp::CloseOutput;
        assert!(b.session_output(write, &[out, block]).is_err());
        assert!(b.session_output(close, &[out]).is_err());
        assert!(!b.install.for_output(FileOp::ReadBlock, &[out, block]));
        assert!(b.session_output(write, &[Install(Session), block]).is_err());
        for (offset, n) in [(-1, 0), (4, 1), (0, -1), (2, i32::MAX)] {
            assert!(
                b.session_output(write, &[out, block, Int(offset), Int(n)])
                    .is_err()
            );
        }
        assert_eq!(b.install.written, 0);
        b.bytes[0].copy_from_slice(&[0, 3, 7, 9]);
        b.session_output(write, &[out, block, Int(1), Int(2)])
            .unwrap();
        b.session_output(FileOp::Write, &[out, Int(-1)]).unwrap();
        assert!(b.session_output(close, &[out]).is_err());
        b.session_output(FileOp::Write, &[out, Int(8)]).unwrap();
        assert!(b.session_output(FileOp::Write, &[out, Int(0)]).is_err());
        let grant = b.transfer.take();
        assert!(b.session_output(close, &[out]).is_err());
        b.transfer = grant;
        b.session_output(close, &[out]).unwrap();
        assert!(b.session_output(close, &[out]).is_err());
        assert!(b.session_output(write, &[out, block]).is_err());
    }

    #[test]
    fn full_picker_capacity_streams_from_one_buffer_with_bounded_io() {
        let app = launch();
        let n = drops::MAX_DROP_BYTES;
        let mut b = selected(&app, Arc::new(vec![42; n]));
        let sz = bytes::MAX_LEN;
        let block = b.new_bytes(Int(sz as i32)).unwrap();
        b.install.step = Step::Stream;
        b.install.read_credit = n + 2 * sz;
        let text = b.text_bytes;
        for _ in 0..n / sz {
            let (slot, slice) = b.input_block(&[block]).unwrap();
            b.bytes[slot][slice].fill(42);
            b.session_output(FileOp::WriteBlock, &[Install(Output), block])
                .unwrap();
        }
        b.input_block(&[block]).unwrap();
        b.input_block(&[block]).unwrap();
        assert_eq!(b.input_block(&[block]), Err(Error::Budget));
        b.session_output(FileOp::CloseOutput, &[Install(Output)])
            .unwrap();
        assert_eq!(b.bytes.len(), 1);
        assert_eq!(b.text_bytes, text);
    }

    #[test]
    fn status_callback_is_local_and_cannot_grant_silent_installation() {
        let mut app = launch();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        s.tickets.last = 1;
        s.tickets.staged = Some(1);
        let session = [Install(Manager), Int(1)];
        assert_eq!(
            s.install_call(p, Open, &session, &mut b),
            Err(Error::Framework)
        );
        b.gesture = true;
        s.install_call(p, Open, &session, &mut b).unwrap();
        let receipt = b.allocate_intent().unwrap();
        let nav = crate::dex::Navigation::InitAction;
        let recipient = crate::dex::Navigation::SetPackage;
        assert!(
            s.navigate(
                p,
                nav,
                &[receipt, Value::Platform("other.app.STATUS")],
                &mut b
            )
            .is_err()
        );
        s.navigate(
            p,
            nav,
            &[receipt, Value::Platform("dev.orbita.courier.NOTIFY")],
            &mut b,
        )
        .unwrap();
        let args = [Value::This, Int(1), receipt, Int(0x0a00_0000)];
        assert!(s.install_call(p, Broadcast, &args, &mut b).is_err());
        assert!(
            s.navigate(
                p,
                recipient,
                &[receipt, Value::Platform("other.app")],
                &mut b
            )
            .is_err()
        );
        s.navigate(p, recipient, &[receipt, Value::PackageName], &mut b)
            .unwrap();
        let mut wrong = args;
        wrong[3] = Int(-1);
        assert!(s.install_call(p, Broadcast, &wrong, &mut b).is_err());
        let pending = s
            .install_call(p, Broadcast, &args, &mut b)
            .unwrap()
            .unwrap();
        assert!(s.install_call(p, Broadcast, &args, &mut b).is_err());
        let sender = s
            .install_call(p, Sender, &[pending], &mut b)
            .unwrap()
            .unwrap();
        assert!(s.pending.is_none());
        s.revoke_archive();
        assert!(
            s.install_call(p, Commit, &[Install(Session), sender], &mut b)
                .is_err()
        );
        assert!(s.pending.is_none());
    }
}
