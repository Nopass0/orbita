//! One immutable row attached to a confirmed document. No provider lookup,
//! SQLite, parent directory, global identifier or caller-supplied URI string.
use super::*;
use crate::dex::CursorOp;

const NAME: &str = "_display_name";
const SIZE: &str = "_size";
const MIME: &str = "mime_type";
const COLUMNS: [&str; 3] = [NAME, SIZE, MIME];
const CURSORS: usize = 4;

pub(super) struct Document {
    name: Arc<str>,
    cursors: Vec<Cursor>,
}

struct Cursor {
    columns: Vec<&'static str>,
    first: bool,
    closed: bool,
}

impl Grant {
    pub(in crate::activity) fn bind_document(&mut self, name: &str) -> Result<()> {
        if self.action != DROP
            || self.mime == APK_MIME
            || self.document.is_some()
            || name.is_empty()
            || name.len() > 255
            || name.starts_with('.')
            || name.trim() != name
            || name.contains(['/', '\\'])
            || !preferences::plain(name)
        {
            return Err(Bad);
        }
        self.document = Some(Document {
            name: Arc::from(name),
            cursors: Vec::new(),
        });
        Ok(())
    }
}

impl Budget {
    fn document(&mut self) -> Result<&mut Document> {
        if !self.selected || self.archive.is_some() {
            return Err(Bad);
        }
        self.transfer
            .as_mut()
            .filter(|g| g.action == DROP && g.mime != APK_MIME)
            .and_then(|g| g.document.as_mut())
            .ok_or(Bad)
    }

    pub(in crate::activity) fn document_arguments(&mut self, args: &[Value]) -> Result<()> {
        if self.gesture
            || self.watching
            || self.configuration.is_some()
            || args != [Value::Transfer(Ref::Uri), Value::Resolver]
        {
            return Err(Bad);
        }
        self.document().map(|_| ())
    }

    pub(in crate::activity) fn projection(&mut self, count: i32) -> Result<Value> {
        self.document()?;
        if !(1..=COLUMNS.len() as i32).contains(&count) {
            return Err(Bad);
        }
        let Value::Array(id) = self.array(count)? else {
            return Err(Bad);
        };
        Ok(Value::Projection(id))
    }
}

impl State {
    // All six consecutive registers were checked by the DEX decoder.
    pub(in crate::activity) fn query_document(
        &self,
        p: &Program,
        b: &mut Budget,
        frame: &Frame,
        first: u8,
    ) -> Result<Value> {
        use Value::{Int, Resolver, Transfer};
        let start = usize::from(first);
        let Some(
            [
                Some(Resolver),
                Some(Transfer(Ref::Uri)),
                Some(projection),
                Some(Int(0)),
                Some(Int(0)),
                Some(Int(0)),
            ],
        ) = frame.regs.get(start..start + 6)
        else {
            return Err(Bad);
        };
        if b.document()?.cursors.len() >= CURSORS {
            return Err(Error::Budget);
        }
        let columns = match *projection {
            Int(0) => COLUMNS.to_vec(),
            Value::Projection(slot) => {
                let row = b.arrays.get(usize::from(slot)).ok_or(Bad)?;
                if !(1..=COLUMNS.len()).contains(&row.len()) {
                    return Err(Bad);
                }
                let mut used = 0;
                let mut out = Vec::new();
                for &cell in row {
                    let name = cell.string_ref(p, self)?;
                    used += name.len();
                    let column = COLUMNS.into_iter().find(|key| *key == name).ok_or(Bad)?;
                    if out.contains(&column) {
                        return Err(Bad);
                    }
                    out.push(column);
                }
                b.charge(used)?;
                out
            }
            _ => return Err(Bad),
        };
        // Snapshot the requested order. Subsequent array writes cannot
        // change the cursor, and a closed index is never recycled.
        let document = b.document()?;
        let id = document.cursors.len();
        document.cursors.push(Cursor {
            columns,
            first: false,
            closed: false,
        });
        Ok(Transfer(Ref::Cursor(id as u8)))
    }

    pub(super) fn cursor_call(
        &mut self,
        p: &Program,
        op: CursorOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Value::Int;
        let [Value::Transfer(Ref::Cursor(slot)), rest @ ..] = args else {
            return Err(Bad);
        };
        let grant = b.transfer.as_ref().ok_or(Bad)?;
        let mime = grant.mime;
        let size = i32::try_from(grant.bytes.len()).map_err(|_| Bad)?;
        let doc = b.document()?;
        let cursor = doc.cursors.get_mut(usize::from(*slot)).ok_or(Bad)?;
        let value = match (op, rest) {
            (CursorOp::Close, []) => {
                cursor.closed = true;
                return Ok(None);
            }
            _ if cursor.closed => return Err(Bad),
            (CursorOp::First, []) => {
                cursor.first = true;
                Int(1)
            }
            (CursorOp::Count, []) => Int(1),
            (CursorOp::Column, [key]) => {
                let name = key.string_ref(p, self)?;
                let id = cursor.columns.iter().position(|column| *column == name);
                b.charge(name.len())?;
                Int(id.map_or(-1, |n| n as i32))
            }
            (_, [Int(i)]) if cursor.first => {
                let index = usize::try_from(*i).map_err(|_| Bad)?;
                let column = *cursor.columns.get(index).ok_or(Bad)?;
                match (op, column) {
                    (CursorOp::Text, NAME) => {
                        let name = Arc::clone(&doc.name);
                        b.charge(name.len())?;
                        self.keep_text(&name, &mut b.live)?
                    }
                    (CursorOp::Text, MIME) => Value::Platform(mime),
                    (CursorOp::Text, SIZE) => Value::Number(size),
                    (CursorOp::Int, SIZE) => Int(size),
                    (CursorOp::Long, SIZE) => Value::Long(i64::from(size)),
                    _ => return Err(Bad),
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Value::{Int, Platform as S, Transfer};
    const URI: Value = Transfer(Ref::Uri);

    fn setup() -> (Activity, Budget, Frame) {
        let app = crate::Package::inspect(
            include_bytes!("../../../tests/attach/Attachment.apk").to_vec(),
        )
        .unwrap()
        .launch()
        .unwrap();
        let mut b = Budget::new(&app.state).unwrap();
        let mut grant = Grant::selection("text/plain", b"Sample".to_vec()).unwrap();
        grant.bind_document("Note.txt").unwrap();
        b.transfer = Some(grant);
        b.selected = true;
        let method = app.state.screen.activity_result.unwrap();
        let mut frame = Frame::new(
            &app.program,
            method,
            &[Value::This, Int(105), Int(-1), Value::Selection],
        )
        .unwrap();
        for (i, arg) in [Value::Resolver, URI, Int(0), Int(0), Int(0), Int(0)]
            .into_iter()
            .enumerate()
        {
            frame.put(i as u8, arg);
        }
        (app, b, frame)
    }

    #[test]
    fn query_requires_an_opaque_live_selection_and_no_database_arguments() {
        let (app, mut b, mut frame) = setup();
        let call = |b: &mut Budget, f: &Frame| app.state.query_document(&app.program, b, f, 0);
        for (n, value) in [
            (0, Value::This),
            (1, Value::Uri(0)),
            (1, S("content://orbita.local/selection")),
            (1, Value::ArchiveUri),
            (2, Value::Array(0)),
            (3, S("1")),
            (4, Value::Projection(0)),
            (5, S("_size")),
        ] {
            let saved = frame.get(n).unwrap();
            frame.put(n, value);
            assert_eq!(call(&mut b, &frame), Err(Bad));
            frame.put(n, saved);
        }
        assert!(
            app.state
                .query_document(&app.program, &mut b, &frame, u8::MAX)
                .is_err()
        );
        assert!(b.document().unwrap().cursors.is_empty());
        b.selected = false;
        assert_eq!(call(&mut b, &frame), Err(Bad));
        b.selected = true;
        b.transfer.as_mut().unwrap().action = END;
        assert_eq!(call(&mut b, &frame), Err(Bad));
        b.transfer = None;
        assert_eq!(call(&mut b, &frame), Err(Bad));
    }

    #[test]
    fn query_rejects_non_string_unsupported_duplicate_and_incomplete_columns() {
        let (app, mut b, mut frame) = setup();
        assert!(b.projection(0).is_err() && b.projection(4).is_err());
        let array = b.projection(2).unwrap();
        frame.put(2, array);
        for bad in [Int(0), Value::Integer(0), URI] {
            assert!(b.store(array, 0, bad).is_err());
        }
        assert!(b.store(array, 2, S(NAME)).is_err());
        b.store(array, 0, S(SIZE)).unwrap();
        let query = |b: &mut Budget| app.state.query_document(&app.program, b, &frame, 0);
        assert_eq!(query(&mut b), Err(Bad));
        for column in [SIZE, "_id", "_data", "path", "_size "] {
            b.store(array, 1, S(column)).unwrap();
            assert_eq!(query(&mut b), Err(Bad));
        }
        b.store(array, 1, S(MIME)).unwrap();
        b.text_bytes = 1;
        assert_eq!(query(&mut b), Err(Error::Budget));
        assert!(b.document().unwrap().cursors.is_empty());
    }

    #[test]
    fn one_row_cursor_snapshots_column_order_expires_and_never_recycles_ids() {
        let (mut app, mut b, mut frame) = setup();
        let array = app
            .state
            .drop_call(
                &app.program,
                DropOp::Projection,
                &[S(SIZE), S(MIME), S(NAME)],
                &mut b,
            )
            .unwrap()
            .unwrap();
        frame.put(2, array);
        let cursor = app
            .state
            .query_document(&app.program, &mut b, &frame, 0)
            .unwrap();
        b.store(array, 0, S(NAME)).unwrap();
        let mut call = |b: &mut Budget, kind, args: &[Value]| {
            app.state
                .drop_call(&app.program, DropOp::Cursor(kind), args, b)
        };
        use CursorOp as C;
        assert_eq!(call(&mut b, C::Count, &[cursor]), Ok(Some(Int(1))));
        assert_eq!(
            call(&mut b, C::Column, &[cursor, S(NAME)]),
            Ok(Some(Int(2)))
        );
        assert_eq!(
            call(&mut b, C::Column, &[cursor, S("_data")]),
            Ok(Some(Int(-1)))
        );
        assert_eq!(call(&mut b, C::Long, &[cursor, Int(0)]), Err(Bad));
        assert_eq!(call(&mut b, C::First, &[cursor]), Ok(Some(Int(1))));
        assert_eq!(
            call(&mut b, C::Long, &[cursor, Int(0)]),
            Ok(Some(Value::Long(6)))
        );
        assert_eq!(call(&mut b, C::Int, &[cursor, Int(0)]), Ok(Some(Int(6))));
        assert_eq!(
            call(&mut b, C::Text, &[cursor, Int(1)]),
            Ok(Some(S("text/plain")))
        );
        for i in [-1, 1, 2, 3] {
            assert_eq!(call(&mut b, C::Int, &[cursor, Int(i)]), Err(Bad));
        }
        for _ in 0..2 {
            assert_eq!(call(&mut b, C::Close, &[cursor]), Ok(None));
        }
        assert_eq!(call(&mut b, C::First, &[cursor]), Err(Bad));
        frame.put(2, Int(0));
        for id in 1..CURSORS {
            assert_eq!(
                app.state.query_document(&app.program, &mut b, &frame, 0),
                Ok(Transfer(Ref::Cursor(id as u8)))
            );
        }
        assert_eq!(
            app.state.query_document(&app.program, &mut b, &frame, 0),
            Err(Error::Budget)
        );
        b.transfer = None;
        assert_eq!(
            app.state.drop_call(
                &app.program,
                DropOp::Cursor(C::First),
                &[Transfer(Ref::Cursor(1))],
                &mut b
            ),
            Err(Bad)
        );
    }
}
