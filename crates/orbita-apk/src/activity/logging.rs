//! Session-local android.util.Log.d. No serial output, filesystem path,
//! application-supplied callback or cross-package log reader.
use super::*;
use alloc::collections::VecDeque;

const ENTRIES: usize = 16;
const BYTES: usize = 4096;

#[derive(Clone, Default)]
pub(super) struct DebugLog {
    // Event snapshots share immutable strings. A failed callback drops
    // only its new queue, including any evictions made by that callback.
    records: VecDeque<Arc<Record>>,
    bytes: usize,
}

struct Record {
    tag: Option<String>,
    message: String,
}

impl Record {
    fn size(&self) -> usize {
        self.tag.as_ref().map_or(0, String::len) + self.message.len() + 3
    }
}

impl Activity {
    /// Untrusted debug messages in this session, oldest first. A null
    /// Android tag is distinct from an empty tag. Do not export these
    /// strings to guest serial logs or include them in diagnostic reports.
    pub fn debug_messages(&self) -> impl ExactSizeIterator<Item = (Option<&str>, &str)> {
        self.state
            .preferences
            .debug
            .as_ref()
            .map(|log| log.records.iter())
            .unwrap_or_default()
            .map(|entry| (entry.tag.as_deref(), entry.message.as_str()))
    }
}

impl State {
    pub(super) fn debug_message(
        &mut self,
        p: &Program,
        args: &[Value],
        budget: &mut Budget,
    ) -> Result<Value> {
        let &[tag, message] = args else {
            return Err(Bad);
        };
        let tag = (tag != Value::Int(0))
            .then(|| tag.string_ref(p, self))
            .transpose()?;
        // A null message raises an exception in Android. This service
        // does not coerce a null or an opaque object to printable text.
        let message = message.string_ref(p, self)?;
        // Include a priority byte and two separators in each local charge.
        let size = tag.as_deref().map_or(0, str::len) + message.len() + 3;
        if size > BYTES {
            return Err(Error::Limit);
        }
        budget.charge(size)?;
        let record = Arc::new(Record {
            tag: tag.map(|s| s.into_owned()),
            message: message.into_owned(),
        });
        // A session without logging needs no queue. Other callbacks
        // share the whole snapshot until one of them actually logs.
        let log = Arc::make_mut(self.preferences.debug.get_or_insert_with(Arc::default));
        while log.records.len() >= ENTRIES || log.bytes + size > BYTES {
            log.bytes -= log.records.pop_front().ok_or(Bad)?.size();
        }
        log.records.push_back(record);
        log.bytes += size;
        // AOSP liblog returns one after __android_log_write_log_message.
        Ok(Value::Int(1))
    }
}
