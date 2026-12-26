//! Page-level state to view mapping. No I/O is performed by the painter.
mod finish;
mod input;
use super::*;
use crate::install::Target;
use orbita_fs::provision::{ESP_MIB, Layout, MIB, MIN_DATA_MIB};
use orbita_ui::input::layout_shortcut::KeyboardLayout;

fn sata(t: Target) -> String {
    format!(
        "SATA  {:02X}:{:02X}.{}  /  {}",
        0, t.sata.device, t.sata.function, t.sata.port
    )
}
fn size(mib: u32, lang: Language) -> String {
    if mib >= 1024 {
        format!(
            "{}.{:02} {}",
            mib / 1024,
            (mib % 1024) * 100 / 1024,
            lang.text("ГиБ", "GiB")
        )
    } else {
        format!("{} {}", mib, lang.text("МиБ", "MiB"))
    }
}

impl Canvas<'_> {
    pub(super) fn content(&mut self) {
        if self.w.input.inspecting {
            self.input_info();
            return;
        }
        let next = self.tr("Далее", "Continue");
        let w = self.w;
        let lang = w.prefs.language;
        let keyboard = match w.prefs.keyboard {
            KeyboardLayout::English => self.tr("Английская · US", "English · US"),
            KeyboardLayout::Russian => "Русская · ЙЦУКЕН",
        };
        let language = if lang == Language::Russian {
            "Русский"
        } else {
            "English"
        };
        let region = w.prefs.region.map_or("UTC", |r| r.label(lang));
        match w.page {
            Page::Home => {
                self.label(
                    self.rect(54., 56.),
                    self.tr("Добро пожаловать", "Welcome to Orbita"),
                    font(37., Face::Sans600),
                    self.c.text,
                );
                self.label(
                    self.rect(110., 30.),
                    self.tr("Как запустить Orbita OS?", "How would you like to start?"),
                    text::BODY_LG,
                    self.c.hint,
                );
                self.choice(
                    Item::Demo,
                    174.,
                    Icon::IPlay,
                    self.tr("Попробовать с USB", "Try from USB"),
                    self.tr(
                        "Без установки и записи на диски",
                        "Run in memory without writing to disks",
                    ),
                    w.focus == Item::Demo,
                );
                self.choice(
                    Item::Setup,
                    277.,
                    Icon::IDrive,
                    self.tr("Установить Orbita", "Install Orbita"),
                    self.tr("На отдельный пустой диск", "Use a separate empty disk"),
                    w.focus == Item::Setup,
                );
                self.icon(
                    Rect::new(self.body.x, self.body.y + 394., 26., 34.),
                    Icon::IShield,
                    self.c.accent,
                    19.,
                );
                let r = self.rect(395., 29.);
                self.label(
                    Rect::new(r.x + 35., r.y, r.w - 35., r.h),
                    self.tr(
                        "В деморежиме файлы исчезнут после выключения.",
                        "In demo mode, files disappear when you shut down.",
                    ),
                    DETAIL,
                    self.c.hint,
                );
                self.help();
            }
            Page::Locale => {
                self.heading(
                    self.tr("Язык и регион", "Language & region"),
                    self.tr(
                        "Эти параметры можно изменить в настройках.",
                        "You can change these preferences later in Settings.",
                    ),
                );
                self.row(
                    Item::Language,
                    127.,
                    Icon::IGlobe,
                    self.tr("Язык", "Language"),
                    language,
                );
                self.row(
                    Item::Zone,
                    196.,
                    Icon::IClock,
                    self.tr("Часовой пояс", "Time zone"),
                    region,
                );
                self.row(
                    Item::Keyboard,
                    265.,
                    Icon::IKeypad,
                    self.tr("Раскладка", "Keyboard"),
                    keyboard,
                );
                self.row(
                    Item::Theme,
                    334.,
                    Icon::IPalette,
                    self.tr("Оформление", "Appearance"),
                    if self.c.dark {
                        self.tr("Тёмное", "Dark")
                    } else {
                        self.tr("Светлое", "Light")
                    },
                );
                self.footer(next);
            }
            Page::Zone => {
                self.heading(
                    self.tr("Часовой пояс", "Time zone"),
                    self.tr(
                        "Поиск по названию города или региона на английском.",
                        "Search for a city or region using its IANA name.",
                    ),
                );
                self.field(
                    Item::Search,
                    self.rect(116., 48.),
                    self.tr("Найти", "Search"),
                    &w.filter,
                    false,
                );
                for (i, zone) in w
                    .zones
                    .iter()
                    .enumerate()
                    .skip(w.offset)
                    .take(Wizard::VISIBLE)
                {
                    self.select(
                        Item::Location(i),
                        176. + (i - w.offset) as f32 * 58.,
                        zone.label(lang),
                        zone.name(),
                        w.prefs.region == Some(*zone),
                    );
                }
                if w.zones.is_empty() {
                    self.centered(
                        self.rect(234., 55.),
                        self.tr("Ничего не найдено", "No matches"),
                        BODY,
                        self.c.hint,
                    )
                }
                self.scroll_hint(w.zones.len(), 176.);
                self.feedback(self.tr(
                    "Стрелки или Page Up / Page Down для прокрутки",
                    "Use arrows or Page Up / Page Down to scroll",
                ));
                self.footer(next);
            }
            Page::Network => {
                self.heading(
                    self.tr("Подключение к сети", "Network"),
                    self.tr(
                        "Выберите режим сети для первого запуска.",
                        "Choose a network setting for the first boot.",
                    ),
                );
                self.choice(
                    Item::Offline,
                    150.,
                    Icon::IPlane,
                    self.tr("Без подключения", "Stay offline"),
                    self.tr(
                        "Не запускать сетевой адаптер",
                        "Leave the network adapter off",
                    ),
                    !w.prefs.ethernet,
                );
                self.choice(
                    Item::Ethernet,
                    251.,
                    Icon::ILink,
                    "Ethernet",
                    self.tr(
                        "Автоматически получить адрес по DHCP",
                        "Get an address automatically with DHCP",
                    ),
                    w.prefs.ethernet,
                );
                self.feedback(self.tr(
                    "Для установки подключение не требуется.",
                    "An internet connection is not needed for installation.",
                ));
                self.footer(next);
            }
            Page::Disk => {
                self.heading(
                    self.tr("Диск для Orbita", "Destination disk"),
                    self.tr(
                        "Подходят только полностью пустые диски SATA.",
                        "Only completely empty SATA drives are supported.",
                    ),
                );
                let count = w.targets.len();
                if count == 0 {
                    self.icon(self.rect(166., 53.), Icon::IDrive, self.c.hint, 46.);
                    self.centered(
                        self.rect(233., 34.),
                        self.tr("Нет доступных дисков", "No supported drives found"),
                        SMALL_TITLE,
                        self.c.text,
                    );
                    self.centered(
                        self.rect(267., 28.),
                        self.tr(
                            "Нужен SATA-диск с секторами 512 байт.",
                            "A SATA disk with 512-byte sectors is required.",
                        ),
                        DETAIL,
                        self.c.hint,
                    );
                } else {
                    for (i, target) in w
                        .targets
                        .iter()
                        .enumerate()
                        .skip(w.offset)
                        .take(Wizard::VISIBLE)
                    {
                        self.select(
                            Item::Drive(i),
                            119. + (i - w.offset) as f32 * 58.,
                            &sata(*target),
                            &size(target.sectors / MIB, lang),
                            w.target == Some(*target),
                        )
                    }
                    self.scroll_hint(count, 119.);
                }
                let r = self.rect(354., 36.);
                self.button(
                    Item::Refresh,
                    Rect::new(r.x, r.y, 119., r.h),
                    self.tr("Обновить", "Refresh"),
                    false,
                );
                let info = if count == 0 {
                    self.tr("Съёмные носители исключены", "Removable media are excluded")
                } else {
                    self.tr(
                        "Данные на диске остановят установку",
                        "Any data on the drive will stop setup",
                    )
                };
                self.label(
                    Rect::new(r.x + 134., r.y, r.w - 134., r.h),
                    info,
                    CAP,
                    self.c.hint,
                );
                self.feedback("");
                self.footer(next);
            }
            Page::Partitions => self.partitions(),
            Page::Owner => {
                self.heading(
                    self.tr("Владелец", "Owner account"),
                    self.tr(
                        "Для входа после установки. Ввод здесь в раскладке US.",
                        "Sign in after installation. Use the US layout here.",
                    ),
                );
                self.field(
                    Item::Name,
                    self.rect(124., 55.),
                    self.tr("Имя", "Name"),
                    &w.name,
                    false,
                );
                let kind = if w.pin {
                    self.tr("Код", "PIN")
                } else {
                    self.tr("Пароль", "Password")
                };
                self.field(Item::Secret, self.rect(190., 55.), kind, "", true);
                self.field(
                    Item::Repeat,
                    self.rect(256., 55.),
                    self.tr("Ещё раз", "Confirm"),
                    "",
                    true,
                );
                self.button(
                    Item::Kind,
                    self.rect(330., 45.),
                    if w.pin {
                        self.tr("Использовать пароль", "Use a password")
                    } else {
                        self.tr("Использовать код", "Use a PIN")
                    },
                    false,
                );
                self.feedback(if w.pin {
                    self.tr(
                        "Имя латиницей. Код от 6 до 12 цифр.",
                        "Use a Latin name and a PIN with 6 to 12 digits.",
                    )
                } else {
                    self.tr(
                        "Пароль от 8 символов. Диск не шифруется.",
                        "At least 8 characters. This does not encrypt the disk.",
                    )
                });
                self.footer(self.tr("Проверить", "Review"));
            }
            Page::Review => {
                self.heading(
                    self.tr("Всё верно?", "Review installation"),
                    self.tr(
                        "На этом шаге диск ещё не изменён.",
                        "Nothing has been written to the disk.",
                    ),
                );
                if let Some(p) = w.plan {
                    self.info(
                        119.,
                        self.tr("Диск", "Disk"),
                        &format!(
                            "{} · {}",
                            sata(p.target()),
                            size(p.target().sectors / MIB, lang)
                        ),
                    );
                    self.info(
                        161.,
                        self.tr("Разделы", "Partitions"),
                        &format!(
                            "EFI {} + OrbitaFS {}",
                            size(ESP_MIB, lang),
                            size(w.size().unwrap_or(0), lang)
                        ),
                    );
                    self.info(203., self.tr("Владелец", "Owner"), &w.name);
                    self.info(
                        245.,
                        self.tr("Язык и ввод", "Language & input"),
                        &format!("{} · {}", language, keyboard),
                    );
                    self.info(287., self.tr("Часовой пояс", "Time zone"), region);
                    self.info(
                        329.,
                        self.tr("Сеть", "Network"),
                        if w.prefs.ethernet {
                            "Ethernet · DHCP"
                        } else {
                            self.tr("Выключена", "Offline")
                        },
                    );
                    self.feedback(self.tr(
                        "Дальше потребуется отдельное подтверждение.",
                        "You will need to confirm the changes separately.",
                    ));
                    self.footer(self.tr("Подтвердить…", "Confirm…"));
                }
            }
            Page::Confirm => {
                self.heading(
                    self.tr("Подтверждение", "Confirm changes"),
                    self.tr(
                        "Будут созданы таблица GPT и два раздела.",
                        "Setup will create a GPT and two partitions.",
                    ),
                );
                if let Some(p) = w.plan {
                    self.info(
                        119.,
                        self.tr("Только на", "Only on"),
                        &format!(
                            "{} · {}",
                            sata(p.target()),
                            size(p.target().sectors / MIB, lang)
                        ),
                    );
                    self.label(
                        self.rect(195., 27.),
                        self.tr(
                            "Введите четыре цифры для этого диска.",
                            "Type the four digits for this disk.",
                        ),
                        BODY,
                        self.c.text,
                    );
                    self.centered(
                        self.rect(235., 54.),
                        p.digits(),
                        font(38., Face::Mono700),
                        self.c.accent,
                    );
                    self.field(
                        Item::Digits,
                        self.rect(305., 56.),
                        self.tr("Цифры", "Digits"),
                        &w.code,
                        false,
                    );
                    self.feedback(self.tr(
                        "Если найдутся данные, запись не начнётся.",
                        "If the drive contains any data, setup will stop.",
                    ));
                    self.footer(self.tr("Проверить и установить", "Check and install"));
                }
            }
            Page::Working | Page::Complete | Page::Failure | Page::Booting => self.finish(),
        }
    }

    fn help(&mut self) {
        let ink = self.c.hint;
        let prompt = if self.w.input.keyboard {
            self.tr(
                "Стрелки двигают указатель    Enter  Нажать    Esc  Вернуться",
                "Arrows move the pointer    Enter  Click    Esc  Exit pointer mode",
            )
        } else {
            self.tr(
                "↑ ↓  Выбор      Enter  Запустить      Esc  Выход      F6  Указатель",
                "↑ ↓  Select      Enter  Start      Esc  Exit      F6  Mouse keys",
            )
        };
        self.label(self.rect(439., 24.), prompt, CAP, ink);
        self.label(
            self.rect(465., 24.),
            self.tr(
                "F5  Обновить USB      F7  Устройства      F8  Разрешение",
                "F5  Refresh USB      F7  Devices      F8  Resolution",
            ),
            CAP,
            self.c.accent,
        );
    }
    fn partitions(&mut self) {
        let Some(t) = self.w.target else { return };
        let max = Layout::max_data_mib(t.sectors);
        let amount = self.w.size().unwrap_or(0);
        let l = self.w.prefs.language;
        self.heading(
            self.tr("Разметка диска", "Partitions"),
            &format!("{}   ·   {}", sata(t), size(t.sectors / MIB, l)),
        );
        let strip = self.rect(132., 27.);
        let sum = ((t.sectors.saturating_sub(33) / MIB).saturating_sub(1)).max(1) as f32;
        let esp = strip.w * ESP_MIB as f32 / sum;
        let width = strip.w * amount as f32 / sum;
        self.fill(strip, 10., self.c.hint.with_alpha(0.15));
        self.p.push_clip(strip, 10.);
        self.fill(
            Rect::new(strip.x, strip.y, esp.max(1.), strip.h),
            0.,
            Color::rgb_hex(0x00a588),
        );
        self.fill(
            Rect::new(strip.x + esp, strip.y, width, strip.h),
            0.,
            self.c.accent,
        );
        self.p.pop_clip();
        self.info(174., "EFI · FAT32", &size(ESP_MIB, l));
        self.info(
            216.,
            self.tr("Свободно", "Unallocated"),
            &size(
                (t.sectors.saturating_sub(33) / MIB).saturating_sub(1 + ESP_MIB + amount),
                l,
            ),
        );
        let r = self.rect(287., 54.);
        self.chip(Item::Less, Rect::new(r.x, r.y, 52., r.h), Icon::IMinus);
        self.field(
            Item::Size,
            r.inset_xy(64., 0.),
            self.tr("OrbitaFS, МиБ", "OrbitaFS, MiB"),
            &self.w.data,
            false,
        );
        self.chip(
            Item::More,
            Rect::new(r.right() - 52., r.y, 52., r.h),
            Icon::IPlus,
        );
        self.label(
            self.rect(351., 30.),
            &format!(
                "{} – {}   ·   {}",
                size(MIN_DATA_MIB, l),
                size(max, l),
                self.tr("Цифры или кнопки − и +", "Type a size or use − and +")
            ),
            DETAIL,
            self.c.hint,
        );
        self.feedback(self.tr(
            "Свободное место останется неразмеченным.",
            "Remaining space will be left unallocated.",
        ));
        self.footer(self.tr("Далее", "Continue"));
    }
}
