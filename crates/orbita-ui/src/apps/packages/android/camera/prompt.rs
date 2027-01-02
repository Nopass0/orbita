//! This sheet is drawn by Orbita, never by the APK. The package ID must
//! fit in full before an affirmative action becomes available.
use super::*;

pub(in crate::apps::packages::android) fn present(
    cx: &mut AppCx,
    area: Rect,
    key: u64,
    image: &Thumbnail,
) -> Rect {
    let (w, h) = image.1.dimensions();
    let scale = (area.w / w as f32).min(area.h / h as f32);
    let rect = area.center_box(w as f32 * scale, h as f32 * scale);
    cx.ui.p.media_frame(key, rect, image.0, &image.1);
    rect
}

impl Dialog {
    pub(super) fn render(
        &self,
        cx: &mut AppCx,
        body: Rect,
        package: &str,
        cert: &[u8; 32],
        sequence: u64,
    ) -> Option<bool> {
        let lang = cx.settings.language;
        let heading = match self.step {
            Step::Permission => lang.text("Доступ к камере", "Camera permission"),
            Step::Open => lang.text("Открыть камеру?", "Open camera?"),
            Step::Live => lang.text("Камера", "Camera"),
            Step::Review => lang.text("Передать снимок?", "Share this photo?"),
        };
        let detail = match self.step {
            Step::Permission => lang.text(
                "Разрешить камеру на один снимок? Перед отправкой вы сможете проверить фото.",
                "Allow the camera for one photo? Review it before sharing.",
            ),
            Step::Open => lang.text(
                "Откроется системная камера. Приложение увидит только подтверждённый снимок.",
                "The system camera will open. Only the confirmed picture is shared.",
            ),
            Step::Live => lang.text(
                "Приложение не видит видоискатель.",
                "The app cannot see this preview.",
            ),
            Step::Review => lang.text(
                "Только миниатюра, без файла и геоданных.",
                "Thumbnail only, without file or location.",
            ),
        };
        let confirm = match self.step {
            Step::Permission => lang.text("Разрешить", "Allow once"),
            Step::Open => lang.text("Открыть", "Open"),
            Step::Live => lang.text("Снять", "Capture"),
            Step::Review => lang.text("Передать", "Share"),
        };
        super::super::permission::Sheet {
            heading,
            detail,
            confirm,
            icon: Icon::ICamera,
            controls: ["camera-cancel", "camera-allow", "camera-wait"],
            entered: self.entered,
            camera: matches!(self.step, Step::Live | Step::Review)
                .then_some((self.owner, self.preview.as_ref())),
        }
        .render(cx, body, package, cert, sequence)
    }
}
