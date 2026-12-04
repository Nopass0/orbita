//! Размер guest scanout и объединение частых событий от окна QEMU.

/// Наибольшая ширина штатного режима GOP в QEMU.
pub const MAX_WIDTH: u32 = 1920;
/// Наибольшая высота штатного режима GOP в QEMU.
pub const MAX_HEIGHT: u32 = 1080;

/// Ограничивает размер ресурсов, сохраняя пропорции окна с округлением
/// до пикселя. Нулевой размер означает отключённый выход.
pub fn fit_scanout(width: u32, height: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    if width <= MAX_WIDTH && height <= MAX_HEIGHT {
        return Some((width, height));
    }
    let (w, h) = (u64::from(width), u64::from(height));
    let (max_w, max_h) = (u64::from(MAX_WIDTH), u64::from(MAX_HEIGHT));
    if w * max_h > h * max_w {
        Some((MAX_WIDTH, (h * max_w / w).max(1) as u32))
    } else {
        Some(((w * max_h / h).max(1) as u32, MAX_HEIGHT))
    }
}

/// Последний запрошенный размер. Выдаёт его после короткой паузы,
/// чтобы не пересоздавать framebuffer для каждого шага ресайза.
#[derive(Default)]
pub struct ResizeRequest {
    pending: Option<((u32, u32), f64)>,
}

impl ResizeRequest {
    /// Принимает новое разрешение и монотонное время в секундах.
    /// Пустой запрос сбрасывает ожидающий размер.
    pub fn update(&mut self, size: Option<(u32, u32)>, now: f64) {
        if self.pending.map(|(old, _)| old) != size {
            self.pending = size.map(|mode| (mode, now));
        }
    }

    /// Возвращает и удаляет размер после 160 мс без изменений.
    pub fn take_ready(&mut self, now: f64) -> Option<(u32, u32)> {
        let (size, updated) = self.pending?;
        if now - updated < 0.16 {
            return None;
        }
        self.pending = None;
        Some(size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_ultrawide_and_vertical_modes_without_zero_dimensions() {
        assert_eq!(fit_scanout(640, 505), Some((640, 505)));
        assert_eq!(fit_scanout(3440, 1369), Some((1920, 764)));
        assert_eq!(fit_scanout(1600, 2560), Some((675, 1080)));
        assert_eq!(fit_scanout(0, 1080), None);
        assert_eq!(fit_scanout(1, u32::MAX), Some((1, 1080)));
    }

    #[test]
    fn coalesces_drag_events_without_postponing_equivalent_modes() {
        let mut pending = ResizeRequest::default();
        pending.update(Some((800, 600)), 1.0);
        pending.update(Some((1024, 768)), 1.1);
        pending.update(Some((1024, 768)), 1.19);
        assert_eq!(pending.take_ready(1.2), None);
        assert_eq!(pending.take_ready(1.27), Some((1024, 768)));
        assert_eq!(pending.take_ready(2.0), None);
        pending.update(Some((1920, 1080)), 3.0);
        pending.update(None, 3.1);
        assert_eq!(pending.take_ready(4.0), None);
    }
}
