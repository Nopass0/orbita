# Нативные окна рабочего стола (`bg`, `VIEW_*`)

Первый срез: ring-3 приложение публикует версионированную разметку и стили,
ядро разбирает её один раз в удерживаемую сцену `NativeView`, а рабочий стол
показывает окно, обрабатывает нажатия и обновляет подписи без перезапуска.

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

Пакет: сигнатура `OV01`, затем поля `u32le length + bytes`:

1. `title`, `layout`, `css` (UTF-8, до 96 / 8192 / 8192 байт);
2. число действий `u8` (≤ 32), затем имена действий — идентификаторы
   `[A-Za-z0-9_-]{1,48}`, без повторов;
3. до 8 ресурсов `name` + PNG-байты; имя уникально, IHDR-ширина и высота
   ≤ 512, размеры проверяются до декодирования.

Разметка — по одному элементу на строку (до 32 узлов, уникальные `id`):
`<img id="..." src="...">`, `<p id="...">текст</p>`, `<h1 id="...">текст</h1>`,
`<button id="..." data-action="...">текст</button>` (имя действия должно быть
объявлено в пакете; текст ≤ 256 байт без `<`). CSS — только селекторы `#id`
для узлов и свойства `color`, `background` (`#rrggbb`), `height` (≤ 240px),
`font-size` (8–48px), `border-radius` (≤ 64px), `transition-duration`
(≤ 2000ms), `display: none`. Неизвестные теги, селекторы и свойства
отклоняют весь пакет (`NativeView::parse` в
`crates/orbita-ui/src/apps/native.rs`).

## SDK и скаффолд

- `orbita_sdk::view::View::show(title, layout, css, actions, images)` —
  кодирует пакет и возвращает `Option<View>`; `next_action()` ждёт
  `VIEW_EVENT` и переводит индекс в имя действия (`None` при закрытии);
  `text(id, value)` обновляет подпись на месте, не переразбирая макет и
  PNG-ресурсы.
- Шаблон `sdk/ui-template` (`orbit-note`): обычный Cargo-проект с
  `orbita-sdk`, `ui/layout.html`, `ui/style.css` и `assets/alpine.png`
  (встраиваются `include_str!`/`include_bytes!`), манифест `auto = false`.
- `orbita-build new-ui <name>` копирует шаблон в `apps/<name>` (заменяя имя
  пакета `orbit-note`); `orbita-build pack-all --ui-smoke` собирает образ
  `orbita-ui-smoke-pkg.img` с `orbit-note`.

## Хост-проверка и гость

- Host: `NativeView::parse` (отказ при незарегистрированном действии и при
  любом усечении пакета), `card_inside_rounded_clip` (картинка в средней
  зоне окна с закруглёнными углами), `orbita-sdk::view` (длина поля в
  UTF-8), shell-тест `bg`/`jobs`, `ProcessFiles` (общий курсор после `fork`,
  независимый `FD_CLOEXEC`, `exec` закрывает только помеченные), `PipeEnds`
  (флаги концов), `PathLocks::release_matching`.
- Гость (QEMU TCG, software/GOP 1920×1080, `-device virtio-tablet-pci`,
  QMP screendump): ядро собрано с `--features desktop-job-smoke` (автозапуск
  `bg /apps/orbit-note.orbpkg`), в serial:
  `Orbita OS: view smoke ["orbit-note started pid=8"]`,
  `desktop: native window opened`; QMP-клик по кнопке «+ 100 m» даёт
  `desktop: label updated`, подпись меняется с `0 m` на `100 m`, PNG
  отображается в окне «Summit» (кадр — `docs/media/qemu-native-view.jpg`).
- Смешанный C/C++/Rust-образ (`pack-all --mixed-smoke`, `scripts/qemu-fd-smoke.sh`
  и ручной прогон): `exec-probe: FD_CLOEXEC shared offset pipe locks ok`,
  `fork-probe` с COW, группами/сессиями, `SIGCHLD`/`SIGPIPE`,
  `SIGSTOP`/`SIGCONT`/`WUNTRACED`/`WCONTINUED` и таймерным вытеснением.

## Ограничения

- Одновременно работает одна фоновая задача; её кванты делят один
  зарезервированный APP-регион и таблицу процессов с корнем.
- Поддерживается только описанное подмножество HTML/CSS и вертикальная
  раскладка; нет прокрутки, полей ввода, клавиатурного фокуса и вложенных
  элементов.
- PNG-превью рисует программный рендерер; на VirGL-бэкенде остаётся
  однотонный fallback (`surface_sunken`).
- `VIEW_EVENT` без события паркует процесс только при отсутствии других
  готовых процессов; иначе syscall возвращает 0 и SDK опрашивает его в
  цикле до переключения по таймеру.
- Закрытие окна завершает приложение; отдельного протокола закрытия со
  стороны приложения нет.
