<p align="center">
  <img src="docs/media/orbita-hero.webp" alt="Orbita OS — тёмно-синяя обложка с орбитой" width="100%">
</p>

# Orbita OS

**Модульная ОС на Rust для x86-64 UEFI и [ARM64 virt](docs/arm-phone.md).** Рабочий стол,
приложения, оболочка, драйверы и файловая система развиваются в одном репозитории.

[Запуск](#быстрый-запуск) · [Тесты](#проверки-и-производительность) ·
[Прогресс портов](#прогресс-совместимости-и-портирования) ·
[Состояние libc, libm и Rust std](#libc-libm-и-rust-std) ·
[Дорожная карта](docs/roadmap.md) · [История изменений](CHANGELOG.md)

## Рабочий стол, телефон и сервер в QEMU

[Модули и горячая замена](docs/modules.md) · [Сборка в телефоне](docs/screenshots.md#dec24-modules) ·
[Приём вызова во время жеста](docs/screenshots.md#dec24-arm64-ring) ·
[Ярлыки APK](docs/screenshots.md#dec24-arm64-android-shortcuts) · [AV1 и VP9](docs/screenshots.md#dec24-codecs) ·
[Оформление и скорость](docs/desktop-design.md) ·
[Галерея проверок](docs/screenshots.md#dec24-handset) ·
[Редактирование HTML и CSS из Orbita](docs/ui-customization.md) ·
[Сервер без графики](docs/server.md) · [Телефон x86-64](docs/vm.md) ·
[Плеер и веб-страницы](docs/screenshots.md#dec24-63-web) · [Стекло и Vulkan](docs/screenshots.md#dec24-63-vulkan) ·
[Загрузка APK из браузера](docs/screenshots.md#dec24-install) ·
[Оформление телефона](docs/screenshots.md#dec24-63-lens) · [Браузер на двух экранах](docs/screenshots.md#dec24-browser-sites) ·
[Телефон ARM64](docs/arm-phone.md) · [Датчики, камера, вход и запуск APK](docs/screenshots.md#dec24-handset-devices)

Для запуска отдельного ядра на виртуальной плате ARM64 установите
`qemu-system-aarch64` и выполните в корне проекта
`cargo run --locked -p orbita-vm -- build-run qemu 1 768 32 --phone-arm64`.
Добавьте `--network` для подключения к сети, `--smoke` для проверки без окна.
Профиль создаёт временный диск. Для [сохранения файлов между сеансами](docs/arm-phone.md#запуск-из-архива)
в распакованном архиве выполните `python3 run.py --save`. Образ подходит для QEMU virt.
Загрузка на физическом телефоне не проверена.

| Значки и стекло | Свой оттенок | Медиатека | Управление звуком |
| --- | --- | --- | --- |
| ![Стекло](docs/media/orbita-dec24-61-style-glass.webp) | ![Цвет](docs/media/orbita-dec24-61-style-reboot.webp) | ![Аудио](docs/media/orbita-dec24-prism-audio-library.webp) | ![Пауза в шторке](docs/media/orbita-dec24-prism-audio-controls.webp) |

На телефоне удерживайте свободное место под значками, чтобы выбрать
тон и размер, силу стекла и обои. Варианты «Стекло» и «Цвет» подстраиваются
под тему или остаются светлыми и тёмными по вашему выбору. Сдвиньте
ползунок оттенка и посмотрите результат прямо на домашнем экране.
На обоях из файла нажмите пипетку слева от заголовка «Оформление»
и отпустите палец над нужным цветом. Крестик отменяет выбор.
На ПК откройте «Настройки → Оформление». [Те же действия в сценариях](docs/scripting.md#управление-интерфейсом-из-сценария).

Подключите [виртуальные датчики](docs/sensors.md) опцией `--sensors` и откройте
**Монитор → Датчики**. Наклон меняет блик на стекле, поворот перестраивает
окна. Автояркость включается отдельно. Во время разговора датчик приближения
блокирует экран. Нажатие с уже закрытого экрана отбрасывается до отпускания.

| Домашний экран | Уровень и датчики | Центр управления | Браузер с CSS-анимацией |
| --- | --- | --- | --- |
| ![Телефон](docs/media/orbita-dec24-sensors-home.webp) | ![Показания](docs/media/orbita-dec24-sensors-readings.webp) | ![Тема и звук](docs/media/orbita-dec24-sensors-controls.webp) | ![Маршрут в браузере](docs/media/orbita-dec24-sensors-motion-web-changed.webp) |

Потяните за правую часть строки состояния, чтобы открыть быстрые настройки.
Потяните слева для просмотра уведомлений. Выбор кнопок и их порядок
сохраняются после перезагрузки гостя с тем же диском. Во время
прослушивания [аудиозаписи](docs/audio.md) коснитесь кнопки паузы прямо
в шторке. Короткое движение вверх от нижнего края вызывает белую полоску
жестов. Для возврата домой продолжите движение.

Можно перетащить переключатель или коснуться подписи. При нажатии
сквозь прозрачный бегунок видна шкала. [Настройка отклика](docs/desktop-design.md#отклик-регуляторов).

| Домашний экран | Перетаскивание | Свой оттенок | После перезапуска |
| --- | --- | --- | --- |
| ![Значки с камерой](docs/media/orbita-dec24-motion-home.webp) | ![Под пальцем](docs/media/orbita-dec24-motion-tone-contact.webp) | ![Шкалы оттенка](docs/media/orbita-dec24-motion-violet.webp) | ![Размер и палитра](docs/media/orbita-dec24-motion-reboot.webp) |

| Люмен · день | Люмен · ночь |
| --- | --- |
| ![Обои днём](assets/wallpapers/lumen-day.jpg) | ![Обои вечером](assets/wallpapers/lumen.jpg) |

Можно поменять
порядок приложений, стиль кнопок окон и вид Настроек прямо в Редакторе.
Выберите «Вид → Править HTML и CSS» в Проводнике, Калькуляторе, Редакторе,
Терминале, Браузере, «Фото», «Видео» или Настройках. Для оболочки выполните `ui shell edit`. Сохраните
через Ctrl+S, чтобы увидеть результат в открытом окне.

| Меню в тёмной теме | Стеклянные значки в светлой теме |
| --- | --- |
| ![Обычные значки](docs/media/orbita-dec24-prism-venus-launcher.webp) | ![Со стеклом](docs/media/orbita-dec24-glass-clear-day.webp) |

В меню приложений можно перетащить переключатель между сеткой и
[списком](docs/media/orbita-dec24-prism-venus-list.webp).
Двойной щелчок по папке на рабочем столе [открывает Проводник](docs/media/orbita-dec24-prism-pc-opened.webp).

В **Настройках → Аккаунт** можно задать пароль или PIN, завести второго
пользователя и включить автоблокировку. На ПК нажмите Super+L, чтобы
заблокировать сеанс. [Вход, домашние папки и временные права root](docs/accounts.md).

| Вход на ПК | Управление пользователями |
| --- | --- |
| ![Блокировка рабочего стола](docs/media/orbita-dec24-glass-first-lock.webp) | ![Настройки входа](docs/media/orbita-dec24-glass-reboot-settings.webp) |

| Блокировка телефона | Ввод кода | Правка шторки | Инструменты разработчика |
| --- | --- | --- | --- |
| ![Телефон заблокирован](docs/media/orbita-dec24-glass-mobile-lock.webp) | ![Клавиатура](docs/media/orbita-dec24-glass-mobile-passcode.webp) | ![Порядок](docs/media/orbita-dec24-glass-editor.webp) | ![Диагностика по USB](docs/media/orbita-dec24-glass-usb-connected.webp) |

Попробуйте [виртуальную камеру](docs/camera.md) через `--camera`.
Снимите фото, смахните по видоискателю для перехода в режим видео.
Остановите запись и коснитесь миниатюры, чтобы проверить результат
в [медиатеке](docs/photos.md).

| Камера | Запись видео | Фото и клипы | Страница на Vue |
| --- | --- | --- | --- |
| ![Кадр](docs/media/orbita-dec24-motion-camera-live.webp) | ![Идёт запись](docs/media/orbita-dec24-motion-camera-record.webp) | ![Медиатека](docs/media/orbita-dec24-motion-camera-library.webp) | ![Vue 3](docs/media/orbita-dec24-motion-vue-web-result.webp) |

В [браузере](docs/browser.md) на ПК и телефоне проверяются локальные
страницы с Preact, React и Vue, переходы внутри документа, отправка
форм и JSON. [Видеоплеер](docs/video.md) и браузер декодируют H.264
и AAC в поддерживаемых вариантах MP4, конечные списки HLS с fMP4
или MPEG-TS. Первый кадр HLS можно увидеть ещё во время загрузки.
Поддерживается часть WebM с VP8, VP9 и Opus. Поддержка любых сайтов
и прямых эфиров пока не подтверждена.

| Маршрут в тесте React | Отправка формы с перенаправлением |
| --- | --- |
| ![React 19 на ПК](docs/media/orbita-dec24-motion-react-web-changed.webp) | ![Сохранённое значение](docs/media/orbita-dec24-motion-post-web-result.webp) |

| Веб-плеер Plyr на ПК | Перемотка на телефоне |
| --- | --- |
| ![Плеер в браузере](docs/media/orbita-dec24-prism-pc-player-ready.webp) | ![Переход к кадру](docs/media/orbita-dec24-prism-phone-player-seek-logical.webp) |

Для небольших [консольных программ Linux и Windows](docs/compat.md)
доступна команда `compat run`. В QEMU проверены статический ELF64 и PE32+,
включая две сборки `sbase echo`, [`gunzip` из Debian](docs/media/orbita-dec24-prism-debian-output.webp)
и [`make2compdb.exe` из W64DevKit](docs/media/orbita-dec24-prism-windows-output.webp).
Графические приложения и установщики
Windows в этом окружении пока не работают.

Два встроенных интерпретатора выполняют [небольшие приложения Android](docs/apk.md)
и [программы Java](docs/java.md). В «Приложениях» можно посмотреть
запрошенные разрешения и установить тестовый APK. В госте пока нет
проверки подписи APK. Используйте только знакомые тестовые примеры.
В примере [Integer](docs/media/orbita-dec24-prism-integer-result.webp)
нажатия экранных клавиш вызывают обработчик DEX.
Telegram для Android требует функций, которых пока нет.

| Проверка APK | После нажатия +7 | После нажатия −3 | Запуск Java |
| --- | --- | --- | --- |
| ![Сведения о пакете](docs/media/orbita-dec24-motion-review.webp) | ![27](docs/media/orbita-dec24-motion-counter-27.webp) | ![24](docs/media/orbita-dec24-motion-counter-24.webp) | ![CLASS и JAR](docs/media/orbita-dec24-motion-java-jar.webp) |

| Светлая тема | Центр управления |
| --- | --- |
| ![Настройки оформления](docs/media/orbita-dec24-appearance.webp) | ![Настройка уведомлений](docs/media/orbita-dec24-center-notice.webp) |
| **Панель и док** | **Курсор и пользовательские значки** |
| ![Раздел рабочего стола](docs/media/orbita-dec24-day-desk.webp) | ![Выбор значка](docs/media/orbita-dec24-day-ico.webp) |
| **Проводник и сведения о фото** | **Значки приложений из коллекции PNG** |
| ![Плитки Проводника](docs/media/orbita-dec24-files-selected.webp) | ![Коллекция значков](docs/media/orbita-dec24-icons-assigned.webp) |
| **Калькулятор и память** | **Собственное оформление клавиатуры** |
| ![Калькулятор](docs/media/orbita-dec24-calc-degree.webp) | ![После сохранения CSS](docs/media/orbita-dec24-calc-custom.webp) |
| **[Редактор](docs/editor.md) · замена во всём файле** | **Стиль вкладок после Ctrl+S** |
| ![Поиск и замена](docs/media/orbita-dec24-editor-replace.webp) | ![Стиль вкладок](docs/media/orbita-dec24-editor-reload.webp) |
| **[Терминал](docs/terminal.md) · поиск в выводе** | **Вкладки и команды** |
| ![Поиск по выводу](docs/media/orbita-dec24-term-output.webp) | ![Меню терминала](docs/media/orbita-dec24-term-options.webp) |
| **[Браузер](docs/base-apps.md#orbita-browser) · недавние страницы** | **Настройки браузера** |
| ![Новая вкладка](docs/media/orbita-dec24-browser-recent.webp) | ![Поиск и приватность](docs/media/orbita-dec24-browser-settings.webp) |
| **[Видео](docs/video.md) · субтитры** | **Сохранение кадра и другие действия** |
| ![На паузе](docs/media/orbita-dec24-video-paused.webp) | ![Меню плеера](docs/media/orbita-dec24-video-menu.webp) |
| **[Фото](docs/photos.md) · лента снимков** | **Сведения о снимке** |
| ![Галерея](docs/media/orbita-dec24-photos-lake.webp) | ![Гистограмма](docs/media/orbita-dec24-photos-info.webp) |
| **Прилив · день** | **Прилив · ночь** |
| ![Светлые обои](assets/wallpapers/tide-day.jpg) | ![Тёмные обои](assets/wallpapers/tide.jpg) |

| Телефон · тёмная тема | Светлая тема | Браузер |
| --- | --- | --- |
| ![Виджеты](docs/media/orbita-dec24-portrait-home.webp) | ![Светлый вариант](docs/media/orbita-dec24-portrait-home-light.webp) | ![Браузер](docs/media/orbita-dec24-portrait-browser.webp) |

[Уведомления и быстрые настройки](docs/vm.md#уведомления-и-центр-управления)
открываются взмахом от левого или правого края строки состояния.
Порядок регулируется карандашом внутри шторки. На телефоне Терминал
перенесён в «Настройки → Для разработчиков». В Orbita VM можно включить
[передачу статистики кадров по USB](docs/drivers/xhci-debug.md).

| Центр уведомлений | Быстрые настройки | Центр в светлой теме |
| --- | --- | --- |
| ![Уведомления](docs/media/orbita-dec24-glass-notifications.webp) | ![Регуляторы](docs/media/orbita-dec24-glass-controls.webp) | ![Светлый вариант](docs/media/orbita-dec24-glass-controls-light.webp) |

[Заряд и связь](docs/mobile-devices.md) появляются при подключении
устройств. Профиль телефона в Orbita VM включает виртуальные батарею и
модем. Время, уровень сигнала и заряд видны в приложениях.
В [«Телефоне»](docs/mobile-devices.md#телефон) можно принять и завершить
тестовый вызов, нажать цифру во время соединения и открыть журнал.
Модем виртуальной машины работает локально, без передачи голоса.

| Входящий | После ответа | Журнал |
| --- | --- | --- |
| ![Принять или отклонить](docs/media/orbita-dec24-line-incoming.webp) | ![Разговор](docs/media/orbita-dec24-line-answer.webp) | ![Недавние](docs/media/orbita-dec24-line-missed.webp) |

| Главный экран | Сеть и SIM | Браузер |
| --- | --- | --- |
| ![Состояние](docs/media/orbita-dec24-devices-home.webp) | ![Модем](docs/media/orbita-dec24-devices-network.webp) | ![Время и заряд](docs/media/orbita-dec24-devices-browser.webp) |

[Условия съёмки и проверки касаний](docs/screenshots.md#dec24-portrait).
QEMU/TCG, x86-64, программный растр при 100%. На ПК вывод через UEFI GOP,
телефон использует экран VirtIO 2D 480×1040 или область 600×1024 на GOP и один
виртуальный планшет. Обои приведены отдельно.

[Проводник](docs/explorer.md) показывает сетку или список, фильтрует
теги и готовит миниатюры на дополнительном ядре. В контекстном меню
фотографии PNG есть команда «В коллекцию значков». [Кадры проверки
после перезапуска](docs/screenshots.md#dec24-files) и
[правила записи на диск](docs/fs-mirror.md).

В разделе «Язык» можно искать город по русскому названию или
идентификатору IANA, создавать и импортировать переводы оболочки.
Раздел «Экран» управляет ночным светом по местному времени.
[Кадры с проверкой после перезапуска](docs/screenshots.md#dec24-region).

Установка локальных пакетов показывает прогресс. Микшер AC’97 регулирует
громкость поддерживаемых каналов. Сервер запускает встроенный
HTTP-сервис по команде с COM1. [Как запустить три профиля](docs/desktop-update.md).

## Рабочий стол в QEMU

В [режиме VirtIO 2D](docs/displays.md) можно перетаскивать экраны на карте,
выбирать главный, повторять изображение и менять разрешение, поворот,
масштаб и лимит FPS каждого выхода. Неподтверждённая настройка
отменяется через 15 секунд. [Кадры с двух экранов](docs/screenshots.md#dec24-displays).

| Настройки первого экрана | Подтверждение на втором |
| --- | --- |
| ![Карта виртуальных мониторов в QEMU, VirtIO 2D, 100%](docs/media/orbita-dec24-display-settings-1.webp) | ![Новый главный экран, VirtIO 2D, 100%](docs/media/orbita-dec24-display-confirm-2.webp) |

[Кадры Vulkan/Venus](docs/screenshots.md#dec24-vulkan) ·
[Запуск в Orbita VM](docs/vm.md#ускорение-рабочего-стола) ·
[Устройство рендера](docs/drivers/virtio-gpu-backends.md)

<img src="docs/media/orbita-dec24-vulkan-launcher.webp" alt="Меню приложений Orbita, Vulkan через Mesa llvmpipe в QEMU, 1280×800, масштаб 1×" width="100%">

[Нативные приложения Rust std и асинхронный рендер](docs/desktop-runtime.md)
· [Условия проверки](docs/screenshots.md)

<img src="docs/media/orb-photowall.png" alt="Приложение настроек, обои Alpine и нижняя панель в QEMU с GOP, масштаб 1×" width="100%">

| Сетка | Список |
| --- | --- |
| ![Сетка приложений](docs/media/orb-launch.png) | ![Список приложений](docs/media/orb-list.png) |


<table>
<tr>
<td width="50%"><img src="docs/media/qemu-desktop.webp" alt="Рабочий стол Orbita: панели и док" width="100%"></td>
<td width="50%"><img src="docs/media/qemu-launcher.webp" alt="Открытый лаунчер Orbita с поиском и приложениями" width="100%"></td>
</tr>
<tr>
<td><strong>Рабочий стол</strong></td>
<td><strong>Лаунчер, открытый клавишей Super</strong></td>
</tr>
</table>

<table>
<tr>
<td width="50%"><img src="docs/media/qemu-wallpaper-alpine.webp" alt="Альпийское озеро как PNG-обои в Orbita" width="100%"></td>
<td width="50%"><img src="docs/media/qemu-wallpaper-rainforest.webp" alt="Лесная река как PNG-обои в Orbita" width="100%"></td>
</tr>
<tr>
<td><strong>Альпийское озеро</strong></td>
<td><strong>Лесная река</strong></td>
</tr>
<tr>
<td><img src="docs/media/qemu-wallpaper-rice-terraces.webp" alt="Рисовые террасы в Orbita" width="100%"></td>
<td><img src="docs/media/qemu-wallpaper-pixel-castle.webp" alt="Пиксельный замок в Orbita" width="100%"></td>
</tr>
<tr>
<td><strong>Рисовые террасы</strong></td>
<td><strong>Пиксельный замок</strong></td>
</tr>
</table>

[Живая миниатюра окна в доке](docs/screenshots.md#11-док) ·
[Скруглённая карточка «Монитора» в VirGL](docs/screenshots.md#12-скруглённые-тени-в-virgl)

<details>
<summary>Терминал, открытый из работающего рабочего стола</summary>

![Терминал запущенной Orbita после Ctrl+Alt+T](docs/media/qemu-terminal.webp)

</details>

Это кадры **запущенной Orbita** из QEMU, снятые через QMP при 1920×1080
на программном рендерере UEFI GOP. Верхняя обложка — иллюстрация, не кадр ОС.
[Все снимки, профиль VM и инструкция воспроизведения](docs/screenshots.md). [Калькулятор и история в QEMU](docs/screenshots.md#6-история-калькулятора).

## Что работает и что ещё в разработке

| Подсистема | Проверенное состояние |
|---|---|
| Загрузка | x86-64 UEFI/QEMU; загрузка с 512 МиБ и 1024 МиБ проверена на моделях CPU qemu64 и Nehalem. Это не тесты физических ПК. |
| Интерфейс | Настраиваемые оболочка и приложения. На QEMU проверены GOP, VirtIO 2D, VirGL и [Vulkan через Venus](docs/drivers/virtio-gpu-backends.md#проверка-в-qemu). В последнем случае интерфейс вычисляет Vulkan, вывод идёт через ресурс VirGL. Оба графических режима проверены с Mesa на CPU. Производительность физической видеокарты пока не измерялась. |
| Приложения | Нативные Rust-приложения собираются в ORBEXEC и доставляются в FAT-образе. В QEMU проверены примеры hello и sysinfo в ring 3, чтение/запись файла и изоляция сбоя процесса. SDK использует версионированный ABI Orbita. |
| Сеть и устройства | В QEMU проверены AHCI, PS/2, virtio-tablet, e1000, [AC’97](docs/drivers/ac97.md), DHCP и TCP. [HTTP-сервер](docs/server.md) встроен в ядро. Клиент [HTTPS с TLS 1.3](docs/server.md#https) проверен в локальной сети QEMU с тестовым сертификатом. Отдельный серверный профиль работает без GOP и управляется через COM1. |
| Диск и оболочка | OrbitaFS, чтение FAT и доставка пакетов, встроенный shell с ветвлениями, функциями, переменными, пайпами и перенаправлениями. |

**Ограничения.** Поддержка реального оборудования, USB и звука
остаётся частичной. Бинарники Windows и Linux и другие процессорные
архитектуры пока не поддерживаются. Запуск дополнительных ядер CPU
экспериментальный. В нативных приложениях x86-64 доступна часть
[стандартной библиотеки Rust](docs/rust-std.md) и C libc.
Для запуска без графики используйте серверный профиль. Параметр QEMU
`-display none` сам по себе только скрывает окно на хосте.

## Прогресс совместимости и портирования

Шкалы показывают **пройденные этапы на x86-64**, а не процент строк
кода и не прогноз срока выпуска. В зачёт идут только результаты из
`main`; экспериментальные ветки и успешная компиляция без запуска
сюда не входят. Число рядом со шкалой точнее её десяти сегментов.

| Направление | Прогресс | Что уже проверено |
|---|---|---|
| Стандартная C libc (план C11) | `██░░░░░░░░` **20% · 2/10** | Зачтены основы памяти и строк, а также `ctype` в локали C. Файлы, форматирование, время и потоки покрыты частично. |
| Rust `std` | `█░░░░░░░░░` **13% · 1/8** | Зачтены экспериментальная цель и sysroot с upstream `std`. [Обычный Cargo-проект с `fn main()`](docs/rust-std.md) запускается в QEMU; платформенный слой ещё неполон. |
| Стандартная библиотека C++ | `░░░░░░░░░░` **0% · 0/8** | Целевая реализация — настоящая libc++ (LLVM libc++), а не собственный freestanding STL. C++17-запуск и C SDK доступны; порт libc++ ещё не завершён. |
| Кросс-сборка программ по языкам | `████░░░░░░` **44% · 4/9** | Rust (SDK и `std`), C11, C++17 и [Java](docs/java.md). Для Java проверены OpenJDK 21 на хосте, Sum.class и orbit.jar на встроенном интерпретаторе ограниченного профиля. |
| Компиляция внутри Orbita | `░░░░░░░░░░` **0% · 0/9** | Сборка, упаковка и запуск самим гостем ещё не проверены. |
| Приоритетные Rust-крейты | `██████░░░░` **60% · 3/5** | [Serde + Postcard](docs/rust-crate-ports.md) проверены в профилях `no_std + alloc` и upstream `std`; `serde_json` подтверждён с `std`. Rayon и wgpu не зачтены. |
| Готовые программы Linux и Windows | `░░░░░░░░░░` **0% · 0/2** | Нативный ORBEXEC не запускает Linux ELF или Windows PE/Win32 как есть. |

[Критерии этапов и как обновлять шкалы](docs/compatibility-progress.md) ·
[Матрица языков и портов](docs/porting-matrix.md) ·
[Функции C SDK](docs/ports-c.md) · [Профили Rust-крейтов](docs/rust-crate-ports.md)

### libc, libm и Rust std

Срез исходников: [`main@c55bbdc`](https://github.com/Nopass0/orbita/commit/c55bbdcf4d82a679e9c943a0d3096e0c797f91a9) (12 декабря 2026, x86-64).
«Есть в исходниках» и «прошло в госте» здесь различаются.
На этом коммите [CI основной ветки](https://github.com/Nopass0/orbita/actions/runs/48948278953)
подтвердил хостовые тесты, строгий Rustdoc и оба сценария QEMU.
На Windows отдельно прошли [сборка пакетов](https://github.com/Nopass0/orbita/actions/runs/48948278982)
и [запуск эталонной VM](https://github.com/Nopass0/orbita/actions/runs/48948278976).
Это не проверка на физическом ПК.
Нативные C-реализации в SDK не означают полный порт Rust-крейтов
`libc` и `libm`; внутренний `orbita-std` не заменяет upstream `std`.

| Слой | Что реализовано | Где предел |
|---|---|---|
| **C libc Orbita** | Собственный freestanding C SDK: память и строки, `ctype` в локали C, целочисленный и дробный разбор, сортировка, куча, календарные функции и часть `stdio`. `FILE*` умеет буферизованное чтение, позиционирование при чтении, последовательную запись, append и части `printf`/`scanf`. Есть широкие строки, кооперативные потоки C11, атомики и `clock_gettime(CLOCK_MONOTONIC)` с шагом в миллисекунду. В исходниках добавлены адаптеры `<unistd.h>` для дескрипторов и `<dirent.h>` для обхода каталогов; `access`/`faccessat` проверяют mode-биты, real/effective uid/gid (`AT_EACCESS`), ACL, root и `CAP_DAC_OVERRIDE`; `fstatat`/`fchmodat` поддерживают `AT_EMPTY_PATH`. `time()`, C11 `timespec_get(TIME_UTC)` и `clock_gettime(CLOCK_REALTIME)` читают RTC с шагом в секунду; на старом ядре возвращают ошибку. `clock_getres` возвращает шаг источника без чтения часов. В QEMU ring 3 проверены отдельные сценарии C/C++, в том числе атомики и права доступа. | Нет полной C11/POSIX-совместимости, записи с произвольным позиционированием через `FILE*`, интерактивного ввода через C `stdio` или ABI glibc/musl. `access` не проверяет дополнительные группы (используется один gid), а ACL читаются через Orbita VFS, не Linux ABI. `dirent` читает снимок списка и пропускает `.` и `..`. Цель C++ STL — libc++ (LLVM libc++); текущий freestanding-срез не считается STL, совместимый заголовок атомиков не заменяет C++ `std::atomic`. |
| **Математический слой (libm)** | Собственные реализации `<math.h>`: IEEE-754 округление и классификация, `sqrt`, `fmod`, `exp`/`log`/`pow`, тригонометрия и гиперболические функции. На x86-64 задействованы SSE/x87, для ELF `long double` — 80-битный x87. Также есть подмножества `<fenv.h>` и C `<complex.h>` на `double _Complex`. | Это не полный libm: покрытие функций и диапазонов ограничено; нет полного набора комплексных вариантов и C++ `<complex>`. Хостовая точность ниже относится только к проверенному набору входов. |
| **Upstream Rust `std`** | `pack-std` собирает настоящий `libstd` из закреплённого `rust-src` с платформенным слоем Orbita и упаковывает обычный `fn main()` в ORBEXEC. В госте проверены вывод, коллекции, файловый I/O и каталоги (в том числе абсолютный результат `canonicalize`), `SystemTime` от RTC, потоки и синхронизация. В том же сценарии прошли локальные окружение и cwd процесса, запуск дочернего пакета, файловые блокировки, TCP/UDP и IPv4 multicast. Часть математических методов Rust использует тот же C SDK. | Кросс-сборка на хосте, не Cargo внутри Orbita. Куча 256 КиБ, произвольного позиционирования на запись и полного сброса на диск нет. Для Rust `stdin` добавлен блокирующий опрос PS/2 с ASCII; это не полноценный TTY и не ввод через USB. Пилот блокировок не заявляет полноценную POSIX-семантику; прямой DNS проверен на локальной фикстуре, но проверка штатного `lookup_host` для DNS-имени была пропущена. Внешний DNS, IPv6 и TLS не подтверждены. |

До исправления CI хостовые проверки GCC на [исходном срезе `00a74e2`](https://github.com/Nopass0/orbita/commit/00a74e29f3580341d8468c432427fbeae5dc50d5) дали: 302 328 точных
сравнений математического ядра, 98 598 сравнений компонентов комплексных
результатов, максимум **3 ULP** на 5 025 входах для 23 функций
`long double` и **2 ULP** на 20 027 входах для 16 трансцендентных функций.
ULP здесь измеряет отклонение в шагах представления числа, а не скорость.
Отдельно на хосте прошли 35 модульных тестов OrbitaFS и 74 сетевых теста.
Ни эти прогоны, ни сборку пакетов не засчитываем как гостевые тесты.

[Контракты C и libm](docs/ports-c.md) ·
[Сборка и ограничения Rust std](docs/rust-std.md) ·
[История тестов и отдельных реализаций](docs/stages/stage-i-packages.md).

[Замеры первого выбора PNG и кадр QEMU](docs/graphics.md#softwaregop-пропуск-невидимого-центра-блика).

[Как сменить и сохранить фон рабочего стола](docs/wallpaper-png.md#сохранение-фона) ·
[Живые обои: видео и статус эксперимента](https://github.com/Nopass0/orbita/pull/44). В основной ветке они пока не включены.

## Быстрый запуск

Для первого запуска с флешки используйте только [Orbita Live USB](docs/live-usb.md):
x86-64 UEFI, RAM-only, без установки и без доступа ядра к внутренним дискам.


### Разработка в QEMU

Обычная сборка предназначена для тестовых образов дисков. При ошибке
монтирования она продолжает работу в RAM, оставляя диск без записи.
[Как создать пустой том OrbitaFS](docs/vm.md#volumes). Старые ядра до
этой правки могут форматировать диск при ошибке. Не передавайте
физические накопители в QEMU. Для тестового ПК используйте Live USB.

Для запуска VM нужны Rust nightly, QEMU, OVMF и
[dev_manager (dm)](https://github.com/Nopass0/dev_manager).

```bash
dm build        # приложения → ядро → ESP → прошивка
dm start        # загрузка в QEMU; правки можно проверить повторным бутом
dm alias run    # пересборка + запуск
```

Без dm можно отдельно собрать ядро и упаковать приложения. Используй
`cargo kernel`: это алиас проекта с собственным x86-64 UEFI-таргетом,
а не просто стандартный x86_64-unknown-uefi.

```bash
cargo kernel
cargo run --release -p orbita-build -- pack-all
```

### Написать приложение

```bash
dm alias appnew myapp
dm alias pkgbuild
dm start
```

В терминале Orbita: `pkg install myapp`, затем `run myapp`.
[ABI, SDK и формат пакетов](docs/abi-and-apps.md) ·
[Команды и скриптовый язык](docs/scripting.md).

## Проверки и производительность

```bash
cargo test --workspace --exclude orbita-kernel
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace --exclude orbita-kernel
cargo run --release --locked -p orbita-ui --example soft_cpu_probe
python3 -B -m unittest discover -s scripts -p 'test_gui_smoke.py'
```

В локальном тесте программного растеризатора (1920×1080, 24 пробы)
последняя оптимизация снизила время растеризации синтетического кадра
открытия с **162 до 130 мс** по медиане и со **176 до 138 мс** по p95.
Выбранные пиксели дали тот же контрольный хеш. Это замер CPU-растра,
а не FPS и не задержка на физическом ПК.
[Протокол и ограничения измерений](docs/stages/stage-c-graphics.md).
Проверка рабочего стола в CI проходит путь от Проводника до результата
скрипта на диске: папка → подпапка → редактор → терминал → `sh run.sh`.
[Кадр запуска скрипта в QEMU](docs/screenshots.md#5-скрипт-из-той-же-папки) ·
[сценарий и проверки](docs/base-apps.md#сквозной-сценарий-рабочего-стола).
[Поиск Ctrl+R, история терминала и возврат к черновику](docs/base-apps.md#история-терминала).
Счётчик показывает обновления в госте, а не частоту дисплея.
[Диагностика очереди VirGL](docs/graphics.md#метрики-гостя-и-очереди-virgl)
и [замеры подготовки команд, спрайтов и контуров на CPU](docs/graphics.md#cpu-подготовка-команд-на-стенде).
[Повторное использование буферов обводки и фона](docs/graphics.md#cpu-повторное-использование-буферов-обводки-и-фона) проверено подсчётом аллокаций и хешем пикселей.
[Замеры открытия Настроек в Software/GOP](docs/graphics.md#softwaregop-строки-размытия-для-больших-панелей).

## Для разработчиков

- [Архитектура](docs/architecture.md) · [Контракт драйверов](docs/drivers.md) ·
  [Графический бэкенд](docs/graphics.md)
- [Активные треки с критериями приёмки](docs/quality-tracks.md) ·
  [Статус этапов](docs/stages/) · [История изменений](CHANGELOG.md)
- [Стиль Rustdoc, проверка документации и обновление README](docs/documentation.md)
- [Orbita VM: собственный тестовый стенд, Vulkan-окно и изолированный проброс](docs/vm.md)
- [Матрица железа и CPU](docs/hardware-matrix.md) · [Матрица языков и портов](docs/porting-matrix.md)

Изменения производительности сравниваем на одинаковом профиле; изменения
интерфейса проверяем живым вводом и обновляем галерею при видимых изменениях.

Обычные нативные Cargo-приложения с `fn main()` собираются через `orbita-build pack-std`. [Сборка с upstream Rust std](docs/rust-std.md)
