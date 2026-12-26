//! Reports only work observed on the selected drive. A scan is cancellable,
//! writing and final verification are not.
use super::*;
use crate::install::Phase;

impl Canvas<'_> {
    pub(super) fn finish(&mut self) {
        let w = self.w;
        match w.page {
            Page::Booting => {
                let circle = self.rect(98., 88.).center_box(88., 88.);
                self.fill(circle, 44., self.c.accent.with_alpha(0.14));
                self.icon(circle, Icon::IPlay, self.c.accent, 44.);
                self.centered(
                    self.rect(216., 53.),
                    self.tr("Запуск с USB", "Starting from USB"),
                    TITLE,
                    self.c.text,
                );
                self.centered(
                    self.rect(269., 31.),
                    if w.loaded < 1000 {
                        self.tr("Чтение образа с флешки", "Reading image from USB")
                    } else {
                        self.tr("Проверка образа", "Verifying the image")
                    },
                    BODY,
                    self.c.hint,
                );
                let bar = self.rect(333., 9.).inset_xy(44., 0.);
                self.fill(bar, 4.5, self.c.accent.with_alpha(0.14));
                let width = bar.w * f32::from(w.loaded) / 1000.;
                if width > 0. {
                    self.fill(
                        Rect::new(bar.x, bar.y, width, bar.h),
                        4.5f32.min(width / 2.),
                        self.c.accent,
                    );
                }
                self.centered(
                    self.rect(410., 38.),
                    self.tr(
                        "Внутренние диски останутся без изменений.",
                        "Internal drives will remain untouched.",
                    ),
                    DETAIL,
                    self.c.hint,
                );
            }
            Page::Working => {
                let scanning = w.progress.is_some_and(|s| s.phase == Phase::Scan);
                let (step, caption) = match w.progress.map(|p| p.phase) {
                    None => (
                        "",
                        self.tr(
                            "Проверка образа и подготовка профиля",
                            "Checking image and preparing your profile",
                        ),
                    ),
                    Some(Phase::Scan) => (
                        "1 / 4",
                        self.tr(
                            "Проверка пустого диска",
                            "Checking the entire disk for data",
                        ),
                    ),
                    Some(Phase::System) => (
                        "2 / 4",
                        self.tr(
                            "Запись и проверка системы",
                            "Writing and verifying the system",
                        ),
                    ),
                    Some(Phase::Data) => (
                        "3 / 4",
                        self.tr("Создание тома и профиля", "Creating the volume and account"),
                    ),
                    Some(Phase::Publish | Phase::Done) => (
                        "4 / 4",
                        self.tr("Проверка таблицы разделов", "Verifying the partition table"),
                    ),
                };
                self.heading(
                    self.tr("Установка Orbita", "Installing Orbita"),
                    self.tr(
                        "Не извлекайте USB-накопитель.",
                        "Keep the USB drive connected.",
                    ),
                );
                let row = self.rect(185., 40.);
                self.label(row, caption, SMALL_TITLE, self.c.text);
                self.p.text_in(row, &DETAIL, step, self.c.hint, 1.);
                if let Some(progress) = w.progress {
                    let bar = self.rect(242., 10.);
                    self.fill(bar, 5., self.c.accent.with_alpha(0.14));
                    let width = bar.w * f32::from(progress.amount.min(1000)) / 1000.;
                    if width > 0. {
                        self.fill(
                            Rect::new(bar.x, bar.y, width, bar.h),
                            5f32.min(width / 2.),
                            self.c.accent,
                        );
                    }
                    let amount = format!("{}.{:01} %", progress.amount / 10, progress.amount % 10);
                    self.p
                        .text_in(self.rect(264., 29.), &DETAIL, &amount, self.c.accent, 1.);
                    if let Some(t) = w.target {
                        self.label(self.rect(264., 29.), &sata(t), DETAIL, self.c.hint);
                    }
                }
                let detail = if scanning {
                    self.tr(
                        "Esc  Остановить проверку без записи",
                        "Esc  Cancel the check without writing",
                    )
                } else if w.writing {
                    self.tr(
                        "Дождитесь проверки записанных данных.",
                        "Please wait for the written data to be verified.",
                    )
                } else {
                    self.tr("Запись ещё не началась.", "Nothing has been written yet.")
                };
                self.label(self.rect(447., 38.), detail, DETAIL, self.c.hint);
            }
            Page::Failure => {
                let cancelled = w.error == Some(Error::Cancelled);
                let title = if cancelled {
                    self.tr("Проверка отменена", "Check cancelled")
                } else {
                    self.tr("Операция остановлена", "Operation stopped")
                };
                let note = if w.writing {
                    self.tr(
                        "Часть данных могла быть записана.",
                        "Some data may have been written.",
                    )
                } else {
                    self.tr(
                        "Установщик ничего не записал на диск.",
                        "Setup made no changes to the disk.",
                    )
                };
                self.heading(title, note);
                let ink = if cancelled {
                    self.c.accent
                } else {
                    self.c.warn
                };
                self.icon(self.rect(173., 66.), Icon::IShield, ink, 50.);
                let reason = match w.error {
                    Some(Error::Payload) => self.tr(
                        "Не удалось проверить системные файлы.",
                        "Could not verify the system files.",
                    ),
                    Some(Error::Changed) => self.tr(
                        "Устройство изменилось или было отключено.",
                        "The drive changed or was disconnected.",
                    ),
                    Some(Error::Occupied) => self.tr(
                        "На выбранном диске есть данные.",
                        "The selected disk contains data.",
                    ),
                    Some(Error::Cancelled) => self.tr(
                        "Можно вернуться к выбору режима.",
                        "You can return to the start screen.",
                    ),
                    Some(Error::Capacity) => self.tr(
                        "На диске недостаточно места.",
                        "There is not enough space on this disk.",
                    ),
                    Some(Error::Read) => {
                        self.tr("Не удалось прочитать данные.", "Could not read the data.")
                    }
                    Some(Error::Write) => self.tr(
                        "Не удалось завершить запись.",
                        "Could not finish writing the data.",
                    ),
                    Some(Error::Verify) => self.tr(
                        "Проверка записи не пройдена.",
                        "The written data did not pass verification.",
                    ),
                    Some(Error::Profile) => self.tr(
                        "Не удалось создать профиль.",
                        "Could not create your profile.",
                    ),
                    Some(Error::Entropy) => self.tr(
                        "Нет источника случайных чисел.",
                        "No secure random source is available.",
                    ),
                    Some(Error::Memory) => {
                        self.tr("Недостаточно оперативной памяти.", "Not enough memory.")
                    }
                    Some(Error::Unsupported) | None => {
                        self.tr("Устройство не поддерживается.", "Unsupported device.")
                    }
                };
                self.centered(self.rect(251., 33.), reason, SMALL_TITLE, self.c.text);
                if w.error == Some(Error::Occupied) {
                    self.centered(
                        self.rect(292., 30.),
                        self.tr(
                            "Выберите отдельный полностью пустой диск.",
                            "Choose a separate, completely blank drive.",
                        ),
                        DETAIL,
                        self.c.hint,
                    );
                } else if w.writing {
                    self.centered(
                        self.rect(292., 30.),
                        self.tr(
                            "Не загружайте систему с этого диска.",
                            "Do not boot from this drive.",
                        ),
                        DETAIL,
                        self.c.warn,
                    );
                }
                self.button(
                    Item::Back,
                    self.rect(443., 48.).center_box(217., 48.),
                    self.tr("В начало", "Return to start"),
                    true,
                )
            }
            Page::Complete => {
                self.heading(
                    self.tr("Orbita установлена", "Orbita is installed"),
                    self.tr(
                        "Система и данные на диске проверены.",
                        "The system and data on disk have been verified.",
                    ),
                );
                let round = self.rect(142., 82.).center_box(82., 82.);
                self.fill(round, 41., self.c.accent.with_alpha(0.14));
                self.icon(round, Icon::ICheck, self.c.accent, 43.);
                if let Some(target) = w.target {
                    self.info(252., self.tr("Диск", "Drive"), &sata(target));
                }
                self.info(294., self.tr("Администратор", "Administrator"), &w.name);
                self.centered(
                    self.rect(367., 38.),
                    self.tr(
                        "Извлеките USB-накопитель перед перезапуском.",
                        "Remove the USB drive before restarting.",
                    ),
                    BODY,
                    self.c.text,
                );
                self.button(
                    Item::Reboot,
                    self.rect(443., 48.).center_box(217., 48.),
                    self.tr("Перезагрузить", "Restart"),
                    true,
                )
            }
            _ => {}
        }
    }
}
