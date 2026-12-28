//! The PNG and the last partial RX page are needed even when the
//! complete, non-executable second segment remains on the medium.
use super::{
    BLOCK, Checked, Counted, LibraryLaunch, PRIMARY, Range, Result, Telegram, TelegramSectors, Vec,
};
use crate::profile::pages::Window;

pub(super) struct Extra {
    text: Range<usize>,
    pub(super) tail: Vec<u8>,
    png: Vec<u8>,
}

impl Extra {
    pub(super) fn step<R: TelegramSectors>(
        &mut self,
        window: &mut Window<Counted<R>>,
    ) -> Result<Option<usize>> {
        let icon = Telegram::icon_range();
        let (file, out) = if self.tail.len() != self.text.len() {
            (&self.text, &mut self.tail)
        } else if self.png.len() != icon.len() {
            (&icon, &mut self.png)
        } else {
            return Ok(None);
        };
        let left = file
            .len()
            .checked_sub(out.len())
            .ok_or("primary fragment size")?;
        if out.is_empty() {
            out.try_reserve_exact(left)
                .map_err(|_| "primary fragment allocation")?;
        }
        let begin = PRIMARY + file.start + out.len();
        let n = left.min(BLOCK - begin % BLOCK);
        out.extend_from_slice(&window.span(begin..begin + n)?);
        Ok(Some(n))
    }

    pub(super) fn icon(&self) -> Option<&[u8]> {
        if self.tail.len() != self.text.len() {
            return None;
        }
        Telegram::checked_icon_at(&self.png, Telegram::icon_range().start)
    }
}

impl<R: TelegramSectors + Send + 'static> LibraryLaunch<R> {
    /// In addition to complete RX, defer only the verified second LOAD's
    /// full R pages. The PNG, partial tails, writable data and BSS retain
    /// the ordinary checks and eager publication boundaries.
    pub fn open_readonly(disk: R) -> Checked<Self> {
        let mut launch = Self::open_primary(disk)?;
        let (image, origin, _) = launch.primary.as_mut().ok_or("missing primary")?;
        let (text, data) = image.primary_data().ok_or("invalid primary data")?;
        let icon = Telegram::icon_range();
        let (_, extent) = launch.eager.first_mut().ok_or("missing primary extent")?;
        if *origin != text.start
            || extent.start != PRIMARY + text.start
            || extent.end <= PRIMARY + data.end
            || icon.start < data.start
            || icon.end > data.end
        {
            return Err("primary data plan mismatch".into());
        }
        let removed = data.end.checked_sub(*origin).ok_or("primary extent")?;
        launch.total = launch
            .total
            .checked_sub(removed)
            .and_then(|n| n.checked_add(text.len() + icon.len()))
            .ok_or("primary progress")?;
        extent.start += removed;
        *origin = data.end;
        launch.extra = Some(Extra {
            text,
            tail: Vec::new(),
            png: Vec::new(),
        });
        Ok(launch)
    }
}
