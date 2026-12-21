# Нативные окна рабочего стола (`bg`, `VIEW_*`)

Пакет публикует версионированную сцену `NativeView`. Рабочий стол
отвечает за геометрию, фокус, ввод и отрисовку. Логика живёт в процессе
ring 3. [Оконный SDK](sdk-ui.md) обслуживает события и отправляет
изменения подписей. [Справочник разметки](ui-layout.md) описывает
поддерживаемое подмножество HTML/CSS.

## Запуск и жизненный цикл

`bg <app> [args]` помещает процесс в очередь рабочего стола.
`jobs` показывает состояние всех фоновых задач или последний результат.
Ядро хранит до восьми семейств с собственными таблицами страниц и
дескрипторами. [Планировщик](parallel-apps.md) передаёт пользовательские
контексты свободным ядрам. `NATIVE_EXECUTIONS` резервирует общие службы
на BSP для загрузки, системного вызова или локального кванта.

```mermaid
sequenceDiagram
    participant Sh as Оболочка
    participant K as Ядро
    participant App as Приложение ring 3
    participant D as Рабочий стол
    Sh->>K: bg
    K->>App: enter_ring3
    App->>K: VIEW_SHOW с пакетом OV01
    App->>K: VIEW_WAIT
    K->>D: sync_windows и open_native
    D->>D: Ввод, квант другой задачи, кадр
    D->>K: Действие из очереди окна
    K->>App: Возобновление с номером действия
    App->>K: VIEW_PATCH с пакетом OP01
    App->>K: VIEW_WAIT
    D->>K: Закрытие
    K->>App: Возобновление с u64::MAX
    App->>K: Завершение процесса
```

## Операции ABI

| Операция | Аргументы | Возврат |
|---|---|---|
| `VIEW_SHOW` (155) | `a1/a2` — указатель/длина пакета `OV01` (≤ 512 КиБ) | 0 или `u64::MAX`; при ошибке прежний вид сохраняется |
| `VIEW_EVENT` (156) | — | индекс действия начиная с 1, 0 — нет события (повтор/парковка), `u64::MAX` — окно закрыто |
| `VIEW_TEXT` (157) | `a1/a2` — id (≤ 48), `a3/a4` — текст (≤ 256) | 0 или `u64::MAX` |
| `VIEW_WAIT` (170) | `a1` — таймаут мс (0 — бессрочно, ≤ 60000), `a2..a4` = 0 | как `VIEW_EVENT`: действие 1..N, 0 — таймаут/нет события, `u64::MAX` — закрыто/ошибка |
| `VIEW_PREFERENCE` (171) | `a1/a2` — разрешённая настройка (≤ 48 байт), только после действия кнопки | 0 или `u64::MAX`; применяет фиксированный список настроек оформления |
| `VIEW_PATCH` (172) | `a1/a2` задают адрес и длину OP01, `a3/a4` равны 0 | 0 при успехе или `u64::MAX` при отказе |
| `VIEW_OPEN` (173) | `a1/a2` задают цель до 16 байт, `a3/a4` путь или раздел до 1024 байт | 0 при постановке в очередь, иначе `u64::MAX` |
| `VIEW_COPY` (174) | `a1/a2` задают текст UTF-8 до 4096 байт, `a3/a4` равны 0 | 0 при принятии, иначе `u64::MAX` |

Один полученный клик или клавиатурное действие разрешает одну операцию
из `VIEW_OPEN`, `VIEW_COPY` и `VIEW_PREFERENCE`. Таймаут такого права не даёт.
См. [список целей и условий вызова](sdk-ui.md).

Пакет открытия начинается с сигнатуры `OV01`. Перед каждым полем
переменной длины хранится его размер в формате `u32le`.

1. `title`, `layout`, `css` (UTF-8, до 96 / 8192 / 8192 байт);
2. число действий `u8` (≤ 32), затем имена действий — идентификаторы
   `[A-Za-z0-9_.-]{1,48}` (точка допустима для пространств имён вроде
   `calculator.clear`), без повторов;
3. до 8 ресурсов `name` + PNG-байты; имя уникально, IHDR-ширина и высота
   ≤ 512, размеры проверяются до декодирования.

### Пакет обновлений OP01

После четырёх байт `OP01` расположены от 1 до 32 пар «ID, текст».
Каждое поле предваряется длиной в байтах `u32le`. Строки имеют кодировку
UTF-8. ID занимает до 48 байт, текст до 256 байт. Максимальный размер
пакета составляет 9988 байт. Завершающего нуля и счётчика пар нет.
Повтор ID, неизвестный ID, неполная пара и ошибка кодировки отклоняют
весь пакет. Последующие принятые записи до следующего кадра заменяют
предыдущие значения тех же подписей.

`NativeView::parse` проверяет [разметку, стили и лимиты](ui-layout.md)
при получении сцены. `replace_design` проверяет совместимость изменённых
ресурсов с уже зарегистрированными действиями и подписями. Отрисовка
и анимации в `crates/orbita-ui/src/apps/native/paint.rs` не требуют
вызова приложения.

## SDK и шаблон

Для нового кода используйте [Window и Event](sdk-ui.md). Для прежних
приложений доступны также `View` и `Component`.

- `orbita_sdk::view::View::show(title, layout, css, actions, images)` —
  кодирует пакет и возвращает `Option<View>`; `next_action()` ждёт
  `VIEW_EVENT` и переводит индекс в имя действия (`None` при закрытии);
  `wait(timeout_ms)` ждёт `VIEW_WAIT` и возвращает
  `WaitEvent::{Action, Idle, Closed}` для периодического обновления;
  `text(id, value)` обновляет подпись на месте, не переразбирая макет и
  PNG-ресурсы.
- Кнопка привязывает действие через `data-action="..."`,
  `onclick="name()"` или совпадающий `id`; имя обязано быть в списке
  зарегистрированных действий, произвольные выражения отклоняются.
- `orbita_sdk::view::Component` хранит состояние и слушатели `on_click`,
  перерисовывает только изменившиеся подписи и передаёт нажатия в
  обработчики. `preference(setting)` отправляет `VIEW_PREFERENCE` после
  пользовательского клика; ядро принимает только разрешённый список
  настроек оформления.
- Шаблон `sdk/ui-template` (`orbit-note`): обычный Cargo-проект с
  `orbita-sdk`, `ui/layout.html`, `ui/style.css` и `assets/alpine.png`
  (встраиваются `include_str!`/`include_bytes!`), манифест `auto = false`.
- `orbita-build new-ui <name>` копирует шаблон в `apps/<name>` (заменяя имя
  пакета `orbit-note`); `orbita-build pack-all --ui-smoke` собирает образ
  `orbita-ui-smoke-pkg.img` с пакетами приложений и `orbit-note`.

## Калькулятор

`apps/calculator/src/gui.rs` через `orbita_sdk::window!` публикует
макет и 24 разрешённых действия. `Session` и `controls` обрабатывают
выражения, десятичную арифметику и историю до 16 результатов. Операция
копирования передаёт результат в буфер обмена. Копия в
`/home/calculator-copy.txt` сохраняется и на старом ядре.
`bg calculator` открывает пакет, а `run calculator` использует консоль.

[Текущий прогон](screenshots.md) проверяет два вычисления, смену темы,
горячую замену CSS и работу остальных приложений. Ниже оставлены
результаты проверок предыдущих версий.

## Хост-проверка и гость

- Host: `NativeView::parse` (отказ при незарегистрированном действии и при
  любом усечении пакета; строки `<row>`, новые CSS-свойства и анимации),
  `card_inside_rounded_clip` (картинка в средней зоне окна с закруглёнными
  углами), `orbita-sdk::view` (длина поля в UTF-8), shell-тест `bg`/`jobs`,
  `ProcessFiles` (общий курсор после `fork`, независимый `FD_CLOEXEC`,
  `exec` закрывает только помеченные), `PipeEnds` (флаги концов),
  `PathLocks::release_matching`.
- ✅ Host этого среза: `cargo test --workspace --exclude orbita-kernel`
  зелёный, `orbita-ui` 192 passed (1 ignored), `apps/calculator`
  `--locked`: lib 16, bin 13, doctests 4; kernel `cargo kernel` и
  `cargo kernel --features desktop-calculator-smoke` с `-D warnings` —
  0 предупреждений; `pack-all --ui-smoke` собирает `calculator.orbpkg`.
- Гость (QEMU TCG, software/GOP 1920×1080, `-device virtio-tablet-pci`,
  QMP screendump): ядро собрано с `--features desktop-job-smoke` (автозапуск
  `bg /apps/orbit-note.orbpkg`), в serial:
  `Orbita OS: view smoke ["orbit-note started pid=8"]`,
  `desktop: native window opened`; QMP-клик по кнопке «+ 100 m» даёт
  `desktop: label updated`, подпись меняется с `0 m` на `100 m`, PNG
  отображается в окне «Summit» (кадр — `docs/media/qemu-native-view.jpg`).
- ✅ Гость (нативный калькулятор): ядро собрано с
  `--features desktop-calculator-smoke` — при старте автозапускается
  `bg /apps/calculator.orbpkg`; в serial:
  `Orbita OS: native calculator smoke ["calculator started pid=8"]`,
  `desktop: native window opened`, `desktop: label updated result 14`
  (выражение `(3+4)*2`), затем очистка и точный десятичный расчёт:
  `desktop: label updated expression 0,1+0.2`,
  `desktop: label updated result 0.3`,
  `desktop: label updated status История 2/16 · скопировано: 0.3`
  (копирование пишет `/home/calculator-copy.txt`). Скрипт
  `scripts/qemu-native-calculator.py` прошёл: `native calculator smoke passed`;
  в `background.rs` подписи логируются как
  `desktop: label updated <id> <label>` в обеих smoke-фичах
  (`desktop-job-smoke` и `desktop-calculator-smoke`). Кадр —
  `docs/media/qemu-native-calculator.jpg`.
- ✅ Гость (остальные нативные приложения): фичи `desktop-about-smoke`,
  `desktop-monitor-smoke`, `desktop-files-smoke`, `desktop-settings-smoke`,
  `desktop-images-smoke` и сценарии `scripts/qemu-native-app.py --app ...`
  проверены в QEMU. `about` обновляет сведения и сохраняет отчёт,
  `monitor` сам обновляется по `VIEW_WAIT` и переключает паузу/отчёт,
  `files` переходит в `/home`, показывает предпросмотр и возвращается вверх,
  `settings` применяет `theme light`/`theme dark`/`wallpaper` через
  `VIEW_PREFERENCE`, `images` открывает окно ошибки для отсутствующего
  файла и завершается кнопкой «Закрыть». Все шесть хостовых наборов и
  шесть QEMU-сценариев добавлены в CI job `native-ui-smoke`; общий запуск —
  `scripts/qemu-native-ui-smoke.sh`.
- Смешанный C/C++/Rust-образ (`pack-all --mixed-smoke`, `scripts/qemu-fd-smoke.sh`
  и ручной прогон): `exec-probe: FD_CLOEXEC shared offset pipe locks ok`,
  `fork-probe` с COW, группами/сессиями, `SIGCHLD`/`SIGPIPE`,
  `SIGSTOP`/`SIGCONT`/`WUNTRACED`/`WCONTINUED` и таймерным вытеснением.

## Ограничения

- Ядро обрабатывает системные вызовы последовательно на BSP.
  Основной регион занимает 8 МиБ приватной памяти на задачу.
- Поддерживаются вертикальная раскладка с горизонтальными рядами,
  прокрутка и клавиатурный фокус. Произвольной вложенности и
  универсального редактируемого текстового поля в OV01 пока нет.
- Чтение буфера обмена процессами не предусмотрено.
- Текущие снимки и гостевые замеры относятся к Software/GOP.
- У встроенных окон остаются отдельные пути запуска для совместимости.
- `VIEW_EVENT` без события паркует процесс только при отсутствии других
  готовых процессов; иначе syscall возвращает 0 и SDK опрашивает его в
  цикле до переключения по таймеру.
- Закрытие окна завершает приложение; отдельного протокола закрытия со
  стороны приложения нет.
