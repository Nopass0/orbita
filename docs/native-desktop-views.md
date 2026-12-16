# Нативные окна рабочего стола (`bg`, `VIEW_*`)

Первый срез: ring-3 приложение публикует версионированную разметку и стили,
ядро разбирает её один раз в удерживаемую сцену `NativeView`, а рабочий стол
показывает окно, обрабатывает нажатия и обновляет подписи без перезапуска.

Расширение среза: горизонтальные строки `<row>`, свойства `text-align`,
`padding`, `font-family`, анимации кнопок (hover/press) и текста
(`VIEW_TEXT`), а также первый штатный пример — нативное GUI-приложение
`apps/calculator`.

## Запуск и жизненный цикл

- Команда shell `bg <app> [args]` выставляет `ShellHost::background(true)` и
  запускает приложение фоновой задачей (`crates/orbita-shell/src/runtime.rs`,
  `crates/orbita-kernel/src/hosts.rs`). `run` остаётся синхронным; `jobs`
  печатает состояние задачи или последний результат.
- Ядро (`crates/orbita-kernel/src/abi/background.rs`) держит один фоновый
  «семейный» слот: ELF загружается в зарезервированный APP-регион, слот
  `NATIVE_EXECUTIONS` удерживает образ между квантами, планировщик получает
  корневой процесс (`begin_root`) и выполняет его квантами
  `desktop_slice(true)` под таймерным вытеснением LAPIC.
- Между квантами приложение может «припарковаться» в `VIEW_EVENT`, если в
  семействе больше нет готовых процессов (`scheduler::can_park`). Тогда
  кадр `ResumeFrame` сохраняется, `finish_ring3(0)` возвращает управление в
  цикл рабочего стола, и интерфейс продолжает рисоваться. Нажатие кнопки
  заполняет `Bridge::event`; следующий квант ставит `request_switch(&frame)`
  и `enter_ring3` через asm-путь `orbita_resume_frame` возвращает процесс в
  тот же syscall. Код приложения никогда не выполняется внутри кадра
  рабочего стола.
- Закрытие окна передаёт приложению `u64::MAX` из `VIEW_EVENT`; `View::next_action`
  возвращает `None`, приложение завершается, `sync_window(..., finished)`
  закрывает окно и освобождает состояние задачи.

```mermaid
sequenceDiagram
    participant Sh as shell `bg`
    participant K as ядро / планировщик
    participant App as ring-3 приложение
    participant D as Desktop loop
    Sh->>K: start_background(pkg, startup)
    K->>App: квант enter_ring3
    App->>K: VIEW_SHOW (OV01 пакет)
    K->>D: sync_window: open(AppKind::Native)
    App->>K: VIEW_EVENT (нет события)
    K->>D: can_park → park frame, finish_ring3
    D->>D: кадр, ввод, анимации (приложение спит)
    D->>K: клик → sync_window: event = action
    K->>App: resume frame (VIEW_EVENT retry)
    App->>K: VIEW_TEXT("altitude", "100 m")
    App->>K: VIEW_EVENT → снова park
```

## ABI (операции 155–157)

| Операция | Аргументы | Возврат |
|---|---|---|
| `VIEW_SHOW` (155) | `a1/a2` — указатель/длина пакета `OV01` (≤ 512 КиБ) | 0 или `u64::MAX`; при ошибке прежний вид сохраняется |
| `VIEW_EVENT` (156) | — | индекс действия начиная с 1, 0 — нет события (повтор/парковка), `u64::MAX` — окно закрыто |
| `VIEW_TEXT` (157) | `a1/a2` — id (≤ 48), `a3/a4` — текст (≤ 256) | 0 или `u64::MAX` |
| `VIEW_WAIT` (170) | `a1` — таймаут мс (0 — бессрочно, ≤ 60000), `a2..a4` = 0 | как `VIEW_EVENT`: действие 1..N, 0 — таймаут/нет события, `u64::MAX` — закрыто/ошибка |
| `VIEW_PREFERENCE` (171) | `a1/a2` — разрешённая настройка (≤ 48 байт), только после действия кнопки | 0 или `u64::MAX`; применяет фиксированный список настроек оформления |

Пакет: сигнатура `OV01`, затем поля `u32le length + bytes`:

1. `title`, `layout`, `css` (UTF-8, до 96 / 8192 / 8192 байт);
2. число действий `u8` (≤ 32), затем имена действий — идентификаторы
   `[A-Za-z0-9_.-]{1,48}` (точка допустима для пространств имён вроде
   `calculator.clear`), без повторов;
3. до 8 ресурсов `name` + PNG-байты; имя уникально, IHDR-ширина и высота
   ≤ 512, размеры проверяются до декодирования.

### Разметка и строки

Разметка строится построчно; всего до 32 узлов с уникальными `id`.
Базовые элементы (по одному на строку):
`<img id="..." src="...">`, `<p id="...">текст</p>`, `<h1 id="...">текст</h1>`,
`<button id="..." data-action="...">текст</button>` (имя действия должно быть
объявлено в пакете; текст ≤ 256 байт без `<`).

Дополнительно строка `<row id="...">…</row>` группирует дочерние элементы в
горизонтальный ряд: дети ряда делят доступную ширину поровну, между ними
остаётся промежуток 6 px. Строка-контейнер не создаёт узел и не оформляется
CSS-селектором; её `id` нужен только для проверки уникальности и запрета
вложенности.

### CSS

CSS — только селекторы `#id` для узлов и свойства:

| Свойство | Допустимые значения |
|---|---|
| `color`, `background` | `#rrggbb` |
| `height` | ≤ 240px |
| `font-size` | 8–48px |
| `border-radius` | ≤ 64px |
| `padding` | `Npx` |
| `text-align` | `left`, `center`, `right` |
| `font-family` | `mono`, `sans` |
| `transition-duration` | ≤ 2000ms |
| `display` | `none` |

Неизвестные теги, селекторы, недопустимые значения и свойства отклоняют весь
пакет (`NativeView::parse` в `crates/orbita-ui/src/apps/native.rs`).

### Анимации

Анимации выполняет композитор рабочего стола, пока приложение припарковано в
`VIEW_EVENT`; кванты приложения для этого не нужны.

- Кнопки: при наведении и нажатии плавно меняются масштаб и цвет
  (hover/press); длительность задаётся `transition-duration` кнопки.
- Текст: `VIEW_TEXT` запускает pop-анимацию обновлённой подписи — смена
  цвета и масштаба с длительностью из `transition-duration` узла.

Реализация: `draw_node` в `crates/orbita-ui/src/apps/native.rs`; при
`transition-duration: 0` анимации выключены и значения применяются сразу.
Имена действий (`data-action`) допускают точку для пространств имён вроде
`calculator.clear`; id узлов и строк остаются `[A-Za-z0-9_-]{1,48}`.

## SDK и скаффолд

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

## Пример: нативный калькулятор (`apps/calculator`)

`apps/calculator` — нативное GUI-приложение на Rust `std`, использующее
`orbita_sdk::view::View`:

- `ui/layout.html` и `ui/style.css` встраиваются в пакет (`include_str!`):
  28 узлов, в том числе 24 кнопки-действия, дисплей выражения и результата,
  строки описания, статуса и истории. Горизонтальные ряды `<row>` и новые
  CSS-свойства этого среза задают раскладку и анимации.
- `src/gui.rs` публикует окно (`VIEW_SHOW`), получает действия
  (`VIEW_EVENT`) и обновляет подписи (`VIEW_TEXT`); логика вынесена в
  `Session` и `controls` (точная десятичная арифметика, история до 16
  записей, копирование результата).
- Системный буфер обмена через SDK нативным приложениям пока не доступен,
  поэтому копирование записывает точный текст результата в
  `/home/calculator-copy.txt`.
- Без фонового окна (`run calculator`, smoke-запуск `autorun3`) приложение
  откатывается к прежнему CLI/входному файлу:
  `echo 0,1+0.2 > /home/calculator.txt; run calculator`.
- Встроенное окно `AppKind::Calculator` в оболочке переписано под тот же
  адаптивный UI: описание, статус/история, клавиатура 4×6, анимации
  результата/статуса/кнопок; поведение клавиатуры и буфера сохранено.

Другие пакеты того же типа: `apps/about` (сведения о системе и отчёт),
`apps/monitor` (метрики с таймером `View::wait` и паузой), `apps/files`
(навигация и предпросмотр файлов), `apps/settings` (переключение темы,
панели, курсора, анимаций, звука и обоев через `VIEW_PREFERENCE`) и
`apps/images` (декодирование изображений в адресном пространстве
приложения и показ ограниченного RGB-кадра).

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

- Одновременно работает одна фоновая задача; её кванты делят один
  зарезервированный APP-регион и таблицу процессов с корнем.
- Поддерживается только описанное подмножество HTML/CSS: вертикальная
  раскладка с горизонтальными рядами `<row>` (равная ширина, промежуток
  6 px); нет прокрутки, полей ввода, клавиатурного фокуса и произвольной
  вложенности (кроме `<row>`).
- У нативных приложений нет доступа к системному буферу обмена; копирование
  в калькуляторе пишет точный результат в файл `/home/calculator-copy.txt`.
- PNG-превью рисует программный рендерер; на VirGL-бэкенде остаётся
  однотонный fallback (`surface_sunken`).
- Нативный калькулятор пока не умеет открывать окно поверх встроенного
  окна `open calculator`: он запускается как `bg calculator` (или `bg
  /apps/calculator.orbpkg`), а встроенное окно `AppKind::Calculator`
  остаётся отдельным UI с той же логикой; удаление встроенного окна — после
  подтверждённого паритета.
- `VIEW_EVENT` без события паркует процесс только при отсутствии других
  готовых процессов; иначе syscall возвращает 0 и SDK опрашивает его в
  цикле до переключения по таймеру.
- Закрытие окна завершает приложение; отдельного протокола закрытия со
  стороны приложения нет.
