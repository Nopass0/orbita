# Рабочий стол и приложения на Rust std

## Один пакет на приложение

```sh
cargo run --release -p orbita-build -- new-ui summit
cargo run --release -p orbita-build -- pack apps/summit
cargo run --release -p orbita-build -- pack-all
```

Шаблон в [sdk/ui-template](../sdk/ui-template) содержит Rust-код в
`src/main.rs`, HTML и CSS в `ui/`, PNG в `assets/`. Макросы `include_str!`
и `include_bytes!` помещают ресурсы внутрь исполняемого файла в пакете
`.orbpkg`. После загрузки нового образа выполнить `bg summit`.
[Калькулятор](../apps/calculator), [Изображения](../apps/images) и
[Видео](../apps/video) используют разметку и ресурсы из собственных
каталогов. [Проводник](../apps/explorer), [Настройки](../apps/preferences),
[Терминал](../apps/terminal), [Редактор](../apps/editor) и
[Браузер](../apps/browser) работают через [процессный канал SDK](ui-workspaces.md).

В штатном образе 13 пакетов. Кроме восьми графических приложений
поставляются `cc`, `elf`, `hello`, `serde-smoke` и `sysinfo`.
Примеры устаревших окон перенесены в [examples/sdk-demos](../examples/sdk-demos).
Команды `bg monitor` и `bg about` открывают страницы действующих Настроек.
Каждый экземпляр получает собственный PID.
Команды запуска и управление плеером описаны в [справочнике](media-apps.md).

## Окно и процесс

Оконный [SDK](sdk-ui.md) связывает кнопки с действиями Rust через
`Window::bindings` или `Window::actions`. Разметка определяет расположение
и оформление кнопок. Например, обработчик события меняет значение
подписи, не создавая окно заново.

```rust
use orbita_sdk::view::Event;

let mut altitude = 0u32;
orbita_sdk::window!("Summit")
    .images(&[("alpine", include_bytes!("../assets/alpine.png"))])
    .actions(&["climb", "descend", "reset"])
    .run(|event, ui| {
        match event {
            Event::Action("climb") => altitude = altitude.saturating_add(100),
            Event::Action("descend") => altitude = altitude.saturating_sub(100),
            Event::Action("reset") => altitude = 0,
            _ => {}
        }
        ui.text("altitude", format!("{altitude} m"));
    })?;
```

`VIEW_SHOW` публикует сцену OV01. Для обновления подписей SDK передаёт
за событие только изменившиеся значения через `VIEW_PATCH`. Ядро проверяет
весь пакет OP01 до записи первой строки. Команда оформления через
`VIEW_PREFERENCE` требует действия пользователя. Старые вызовы
`Component`, `View::show` и `VIEW_TEXT` сохранены для совместимости.
[Смена HTML и CSS](ui-customization.md) сохраняет состояние процесса.

`bg` запускает до 16 независимых фоновых задач. Каждая получает
приватную область APP размером 16 МиБ, свой корень таблиц страниц,
дескрипторы, состояние планировщика, таймер и очередь событий. Память
выделяется при старте. При её нехватке запуск вернёт ошибку.
`jobs` выводит активные задачи и процессор. Несколько процессов
[выполняются одновременно на AP](parallel-apps.md). Синхронная команда `run hello` может
выполняться между квантами. Долгие синхронные команды всё ещё задерживают
обработку рабочего стола.

Док, меню и переходы к файлам используют пакеты. Путь передаётся загрузчику
одним аргументом. При недоступном пакете оболочка сообщает об ошибке. Компактные
Проводник и Настройки могут открыть полное окно в нужном месте через
`VIEW_OPEN`. Область редактирования и терминальный вывод обслуживаются в Rust.

## Проверка и CI

Хостовые тесты каждого пакета запускаются отдельно с зафиксированным
lockfile: `cargo test --manifest-path apps/<app>/Cargo.toml --locked`.
Для `calculator` дополнительно проверяются `--lib`, `--bin` и `--doc`.
В job `apps-build` эти команды выполняются для `calculator`, `about`,
`monitor`, `files`, `settings`, `images`, `video`, `terminal`, `editor`,
`explorer` и `preferences`.

Гостевые окна проверяются QEMU-смоуками. Ядро собирается с одной из
фич `desktop-calculator-smoke`, `desktop-about-smoke`,
`desktop-monitor-smoke`, `desktop-files-smoke`,
`desktop-settings-smoke`, `desktop-images-smoke`; фича автозапускает
`bg /apps/<app>.orbpkg` и печатает маркер `native <app> smoke`.
`scripts/qemu-native-calculator.py` проверяет вычисления `(3+4)*2=14`,
точный десятичный результат `0.3` и копирование; `scripts/qemu-native-app.py
--app about|monitor|files|settings|images` кликает кнопки через QMP и
сверяет строки `desktop: label updated ...` / `desktop: preference ...`.
Скрипт `settings` проверяет переключение темы и обоев через
`VIEW_PREFERENCE`, `monitor` — срабатывание `VIEW_WAIT` без клика,
`files` — вторую страницу, переход в домашнюю папку, предпросмотр файла
и возврат вверх, `images` — показ штатного Alpine.png и закрытие кнопкой.
Общий запуск с чистой
ESP-директорией, QEMU и OVMF: `scripts/qemu-native-ui-smoke.sh APP
KERNEL_EFI PACKAGE_IMG QEMU OVMF_CODE OVMF_VARS OUTPUT_DIR`.

Job `native-ui-smoke` собирает образ `pack-all --ui-smoke`, для каждого из
шести приложений собирает ядро с соответствующей фичей (`-D warnings`) и
запускает сценарий в QEMU, сохраняя serial-журналы, JSON-результаты и
кадры `screendump` как артефакт `native-ui-proof`.

Для совместного прогона на хосте с Bash соберите тестовое ядро и
образ приложений. Передайте пути к QEMU и двум файлам OVMF в переменных
окружения. Укажите отдельный выходной каталог, который сценарий очистит.

```sh
cargo run --release -p orbita-build -- pack-all
cargo kernel --locked --features desktop-calculator-smoke,desktop-monitor-smoke,desktop-settings-smoke,desktop-files-smoke,desktop-about-smoke,desktop-images-smoke
bash scripts/qemu-native-ui-smoke.sh parallel \
  target/x86_64-orbita-uefi/release/orbita-kernel.efi target/orbita-pkg.img \
  "$QEMU" "$OVMF_CODE" "$OVMF_VARS" target/qemu-six-windows
```

[Сценарий QMP](../scripts/qemu-parallel-ui.py) рассчитан на ускоренную
виртуализацию. Условия и результаты приведены в [галерее](screenshots.md).

Для проверки сохранения пользовательских файлов соберите обычное ядро.
Сценарий `persistence` открывает Калькулятор через поиск, меняет CSS
и загружает гостя второй раз с того же тестового диска. Он сравнивает
содержимое окна до и после перезагрузки, затем проверяет восстановление
штатного вида.

```sh
cargo kernel --locked
bash scripts/qemu-native-ui-smoke.sh persistence \
  target/x86_64-orbita-uefi/release/orbita-kernel.efi target/orbita-pkg.img \
  "$QEMU" "$OVMF_CODE" "$OVMF_VARS" target/qemu-css-reboot
```

## Ввод и кадр

```mermaid
flowchart TD
    Input[Клавиатура и указатель] --> BSP[Основной процессор]
    BSP --> Ready[Очередь готовых семейств]
    Ready --> A[AP с приватным CR3 процесса A]
    Ready --> B[AP с приватным CR3 процесса B]
    A -->|Запрос или прерывание| BSP
    B -->|Запрос или прерывание| BSP
    BSP -->|VIEW_WAIT| Sleep[Действие, таймер, сигнал или закрытие]
    Sleep --> Ready
    BSP --> Scene[Последнее состояние рабочего стола]
    Scene -->|Когда есть свободный работник| AP1[Растеризация на AP1]
    AP1 -->|Крупное изменение| AP2[Свободные AP забирают полосы]
    AP1 --> Done[Готовые области]
    AP2 --> Done
    Done --> BSP
    BSP --> GOP
    Scene --> Virgl
```

Сборка `cargo kernel` использует SSE2. BSP опрашивает устройства, обслуживает
сеть и принимает сохранённые контексты процессов после каждого кванта. Отложенные
окна не занимают кванты. Когда растр занят, поступившие изменения
объединяются. В GOP пишет только BSP. На двух логических процессорах
растеризация идёт на одном AP, на одном весь кадр рисуется синхронно.
[Разбор измерений](render-performance.md) описывает порог деления кадра
и учёт задержек. Virgl использует отдельный путь отправки.

Просмотрщик принимает PNG, JPEG, GIF, WebP, BMP, ICO, [SVG](media-apps.md#изображения), PNM, TGA и QOI.
Публикует через SDK кадр до 1280×720. Изображение вписывается в окно
с сохранением пропорций. Вход до 8 МиБ, предел декодера
8 МиБ при куче 12 МиБ, стороны до 8192. Проводник готовит миниатюры
постепенно, по одной за кадр. На рабочем столе показываются до восьми изображений
из домашнего каталога при запуске, миниатюры до 2 МиБ входных данных.
Бюджет проводника на каталог составляет 4 МиБ.

При запуске и включении звука оболочка подаёт короткий сигнал через AC’97.
Две ноты плавно нарастают и затухают. Пик монофонического PCM 16 кГц
до регулятора громкости ограничен 1440 из 32767. При нулевой громкости
и без устройства PCM сигналов нет. Канал оболочки зарезервирован за PID 0,
очереди приложений остаются независимыми. [Видеоплеер](media-apps.md)
передаёт звуковую дорожку через тот же драйвер.
Для запуска QEMU без звукового устройства
Windows установить `ORBITA_AUDIO=none` перед вызовом `scripts/qemu-run.cmd`.
