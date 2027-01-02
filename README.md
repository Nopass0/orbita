<p align="center">
  <img src="docs/media/orbita-hero.webp" alt="Orbita OS — тёмно-синяя обложка с орбитой" width="100%">
</p>

# Orbita OS

[Незавершённые задачи и запуск проверок на сервере](docs/remaining-work.md) · 24 декабря 2026

[Терминал в штатном ядре](docs/screenshots.md#jan02-source) запускает статические x86-64 утилиты `cat`, `wc` и `cksum` из домашнего каталога по пути к файлу.

В госте [собраны и запущены три ORBEXEC](docs/native-compiler.md#приложение-orbita-из-одного-исходного-файла) на C, C++17 и Rust.
[Компоненты Zed, Bun и Servo](docs/elf-runtime.md#компоненты-из-исходников) прошли 31 тест. Полные сборки остаются в работе.

**Модульная ОС на Rust для x86-64 UEFI и [ARM64 virt](docs/arm-phone.md).** Рабочий стол,
приложения, оболочка, драйверы и файловая система развиваются в одном репозитории.

[Запуск](#быстрый-запуск) · [Тесты](#проверки-и-производительность) ·
[Прогресс портов](#прогресс-совместимости-и-портирования) ·
[Состояние libc, libm и Rust std](#libc-libm-и-rust-std) ·
[Дорожная карта](docs/roadmap.md) · [История изменений](CHANGELOG.md)

В [браузере с V8](docs/screenshots.md#dec30-v8) можно отфильтровать ответ,
сравнить запросы на общей шкале и выгрузить журнал в папку «Загрузки».

[![Панель сети браузера Orbita](docs/media/orbita-dec30-bytes.webp)](docs/screenshots.md#dec30-v8)

В [Orbita Phone](docs/screenshots.md#jan02-70-courier) подписанное Android-приложение
готовит к установке второй APK через [PackageInstaller.Session](docs/apk-archive.md#session).
Пользователь проверяет подпись и разрешения в системной карточке, подтверждает
установку и запускает счётчик.

<a href="docs/screenshots.md#jan02-70-courier"><img src="docs/media/orbita-jan02-70-courier-first-confirm.webp" width="200" alt="Передача копии APK"></a> <a href="docs/screenshots.md#jan02-70-courier"><img src="docs/media/orbita-jan02-70-courier-native-review.webp" width="200" alt="Подтверждение установки"></a> <a href="docs/screenshots.md#jan02-70-courier"><img src="docs/media/orbita-jan02-70-courier-counter-24.webp" width="200" alt="Counter после двух нажатий"></a>

[Plant Light 1.0](docs/apk-sensors.md#plant-light) получает показания датчика освещённости
через API Orbita и рисует график. По выбору лампы и растения приложение пересчитывает
рекомендацию. [Снимки и результаты проверки на двух архитектурах](docs/screenshots.md#jan02-70-plant).

<a href="docs/screenshots.md#jan02-70-plant"><img src="docs/media/orbita-jan02-70-plant-graph.webp" width="200" alt="График освещённости"></a> <a href="docs/screenshots.md#jan02-70-plant"><img src="docs/media/orbita-jan02-70-plant-list.webp" width="200" alt="Выбор растения"></a> <a href="docs/screenshots.md#jan02-70-plant"><img src="docs/media/orbita-jan02-70-plant-fern.webp" width="200" alt="Результат расчёта"></a>

[Orbit Counter 1.0.1](docs/apk-orbit-counter.md) сохраняет значение при повороте телефона.
В [Adaptive](docs/screenshots.md#jan02-70-rotation) приложение выбирает ориентацию, а Orbita загружает разметку
из APK под размер и тему экрана. [Plot и Dial](docs/screenshots.md#jan02-70-canvas) рисуют через Canvas.

[![Счётчик Android при повороте в Orbita Phone](docs/media/orbita-jan02-70-counter-side.webp)](docs/screenshots.md#jan02-70-rotation)

[LightMeter 1.0](docs/apk-lightmeter.md) читает освещённость, [YouTube Link Copier](docs/apk-share.md#link-copier) возвращает
ссылку редактору. Оба исходных APK исполняются в Orbita Phone через нативные обработчики Rust.

<a href="docs/screenshots.md#jan02-70-lightmeter"><img src="docs/media/orbita-jan02-70-lightmeter-bright.webp" width="200" alt="Измеритель света"></a> <a href="docs/screenshots.md#jan02-70-share"><img src="docs/media/orbita-jan02-70-link-reply.webp" width="200" alt="Ответ Android-приложения в Orbita"></a>

[Уведомления, датчики, часы и коллекции в подписанных APK](docs/screenshots.md#jan02-70-apk)
проверены на двух архитектурах. Нажатие на уведомление открывает экран заказа в приложении.

<a href="docs/screenshots.md#jan02-70-apk"><img src="docs/media/orbita-jan02-70-pending.webp" width="200" alt="Центр уведомлений Orbita"> <img src="docs/media/orbita-jan02-70-detail.webp" width="200" alt="Заказ в Android-приложении"></a>

[Очередь Android и личное хранилище приложения на двух архитектурах](docs/screenshots.md#dec30-mainqueue)

[Общий файл Linux и Windows, Steam и APK](docs/screenshots.md#dec30-shared) · [Замеры Telegram с USB](docs/telegram-short-click.md)

<img src="docs/media/orbita-dec30-usb-release.webp" width="640" alt="Telegram Desktop из исходного файла на рабочем столе Orbita">

[Orbita Office](docs/office.md) открывает и сохраняет документы DOCX,
таблицы XLSX с локальными формулами и презентации PPTX.
[Снимки трёх редакторов](docs/screenshots.md#dec27-office)

<img src="docs/media/orbita-dec27-office-slides.webp" width="640" alt="Редактор слайдов Orbita Office">

[Проверка формул IF и COUNTIF в Orbita Office](docs/screenshots.md#dec28-office-formulas)

<img src="docs/media/orbita-dec28-office-formulas.webp" width="640" alt="Таблица с формулами и значениями разного типа в Orbita Office">

В презентациях заголовок и основной текст связаны с полями макета.
[Проверили открытие и повторное сохранение PPTX](docs/screenshots.md#dec28-office-reopen)
через Проводник, а также отдельный экспорт текста слайдов.

<img src="docs/media/orbita-dec28-slides-reopen.webp" width="640" alt="Сохранённая презентация в новом окне Office">

[Orbita Paint](docs/paint.md) входит в набор приложений рабочего стола.
[Рисование и сохранение двух слоёв в Orbita](docs/screenshots.md#dec26-paint)
проверены в QEMU. Открыть новый холст можно командой `bg paint`.

<img src="docs/media/orbita-dec26-paint.webp" width="640" alt="Рисование кистью и заливка в Orbita Paint">

[Нажим USB-пера](docs/screenshots.md#dec28-paint-pressure) регулирует толщину кисти. В Paint чувствительность можно отключить.

<img src="docs/media/orbita-dec28-paint-pressure.webp" width="640" alt="Толщина кисти с нажимом и без него в Paint">

[Снимок экрана в отдельном слое](docs/screenshots.md#dec28-paint-paste) можно
отменить и вернуть. Выделите область по Ctrl+Shift+F12, вернитесь
на холст и нажмите Ctrl+Shift+V в английской раскладке.

<img src="docs/media/orbita-dec28-paint-layer.webp" width="640" alt="Выделенная область рабочего стола на втором слое в Paint">

## Тестовая версия для ПК

[Первые пять минут и команды](docs/test-kit.md) · [Снимки](docs/screenshots.md#dec26-testkit)
· [Сборка и запуск VM](docs/test-kit-vm.md) · [Флешка для демо](docs/setup.md)
· [WireGuard на ПК и телефоне](docs/vpn.md)
· [Проверка смартфона по USB](docs/phone-usb.md)

Выполните `dmx vm-test` для запуска в **Orbita VM** или `dmx setup-test`
для сборки `dist/Orbita-Setup-Test.zip`. На рабочем столе откройте
**Старт.md**, **Lab** и **Устройства**. Для проверки программ Windows,
Linux и Android в комплект уже включены небольшие примеры.

## Прямой запуск в Orbita VM

`dmx vm` открывает рабочий стол, `dmx vm-phone` открывает телефон,
`dmx runvm` запускает терминал гостя. Windows x64 использует Windows
Hypervisor Platform, Linux x86-64 использует KVM. Доступен отдельный
программный режим. [Зависимости, команды Cargo и проверка](docs/vm.md).
Для всех трёх команд включена [сеть с DHCP и DNS](docs/vm.md#сеть-и-https-при-прямом-запуске).
При прямом старте VM передаёт гостю новые случайные байты для HTTPS.
`dmx vm-run` запускает отдельный стенд QEMU с сетевой картой,
автовыбором ускорения и разрешением 1280×720. `dmx vm-offline` запускает
изолированный стенд QEMU/TCG.

[![Рабочий стол Orbita VM с заголовком Vulkan](docs/media/orbita-dec24-67-vm-native.webp)](docs/screenshots.md#direct-vm-modes)

Заголовок показывает фактическое разрешение гостя. Двойной щелчок
разворачивает окно, правый Ctrl+Enter переключает полный экран.
[Размер рабочего стола меняется вместе с окном](docs/vm.md#как-меняется-разрешение).
При сообщении `Vulkan UI submitted` интерфейс гостя
[рисует композитор Vulkan](docs/vm.md#композиция-интерфейса-в-vulkan).
Параметр `--cpu-ui` оставляет расчёт пикселей гостевому процессору.

<a href="docs/screenshots.md#vm-compute"><img src="docs/media/orbita-dec24-68-vm-phone.webp" alt="Домашний экран" width="29%"> <img src="docs/media/orbita-dec24-68-vm-browser.webp" alt="Браузер" width="29%"> <img src="docs/media/orbita-dec24-68-vm-controls.webp" alt="Центр управления" width="29%"></a>

## Рабочий стол, телефон и сервер в QEMU

[Уведомление Linux в Orbita](docs/screenshots.md#dec26-gdbus) · [Запуск программ x86-64](docs/compat.md) · [Проверка формата на диске](docs/screenshots.md#dec27-orbimg) ·
[Уведомления из приложения](docs/app-notifications.md) · [Модули и горячая замена](docs/modules.md) · [Сборка в телефоне](docs/screenshots.md#dec24-modules) ·
[Переключатель приложений телефона](docs/phone-recents.md) · [Кадры переключения](docs/screenshots.md#dec26-phone-recents) ·
[Приём вызова во время жеста](docs/screenshots.md#dec24-arm64-ring) ·
[Ярлыки APK](docs/screenshots.md#dec24-arm64-android-shortcuts) · [AV1 и VP9](docs/screenshots.md#dec24-codecs) ·
[Оформление и скорость](docs/desktop-design.md) ·
[Галерея проверок](docs/screenshots.md#dec24-handset) ·
[Редактирование HTML и CSS из Orbita](docs/ui-customization.md) ·
[Сервер без графики](docs/server.md) · [Телефон x86-64](docs/vm.md) ·
[Плеер и веб-страницы](docs/screenshots.md#dec24-63-web) · [Стекло и Vulkan](docs/screenshots.md#dec24-63-vulkan) ·
[DevTools на ПК и телефоне](docs/screenshots.md#dec26-network) ·
[Переход из APK и установка второго приложения](docs/screenshots.md#dec26-apk-links) ·
[Первый запуск V8 в госте](docs/browser-v8.md) ·
[Отладчик JavaScript](docs/screenshots.md#dec26-sources) ·
[Полноэкранное видео](docs/screenshots.md#dec26-theatre) ·
[Обновление подписанного APK](docs/screenshots.md#dec26-apk-update) ·
[Стек JavaScript](docs/screenshots.md#dec26-scope) ·
[Чтение Markdown](docs/screenshots.md#dec26-markdown) ·
[Два экрана UEFI](docs/screenshots.md#dec26-gop) ·
[Тестовый комплект](docs/screenshots.md#dec26-testkit) ·
[Примеры в Orbita VM](docs/screenshots.md#dec26-vmkit) ·
[Живые страницы и стили](docs/screenshots.md#dec26-web-controls) ·
[Приёмник через пять USB-хабов](docs/screenshots.md#dec26-usb-cascade) ·
[Пробный режим 32∶9](docs/screenshots.md#dec26-panel-trial) ·
[Мышь и клавиатура на одном канале](docs/screenshots.md#dec26-usb-combo) ·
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

В разделе «Анимации» выберите «Быстро», «Обычно» или «Спокойно».
Длительность переходов составит 70, 100 или 140 % от обычной. В терминале
темп меняют команды `prefs motion fast`, `prefs motion standard`
и `prefs motion calm`. Команда `prefs anim off` выключает анимации,
а `prefs anim on` возвращает их с выбранным темпом.
[Так выглядит выбор на телефоне](docs/screenshots.md#dec28-motion).

![Выбор быстрого темпа в оформлении рабочего стола](docs/media/orbita-dec28-motion-desktop.webp)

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

Чтобы [отменить возврат домой](docs/screenshots.md#dec28-phone-lift),
потяните окно обратно к нижнему краю, не отпуская палец. Длительность
восстановления задаётся в [теме телефона](docs/ui-customization.md#значки-и-экран-телефона).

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

| [Загрузки рядом с адресом](docs/screenshots.md#dec26-glass-browser) | [Светлая тема](docs/ui-customization.md#стекло-окна-панели-браузера-и-проводника) |
| --- | --- |
| ![Сохранение архива PyPI](docs/media/orbita-dec26-69-glass-menu.webp) | ![Браузер в светлой теме](docs/media/orbita-dec26-69-glass-light.webp) |

В [браузере](docs/browser.md) на ПК и телефоне проверяются локальные
страницы с Preact, React и Vue, переходы внутри документа, отправка
форм и JSON. [Видеоплеер](docs/video.md) и браузер декодируют H.264
и AAC в поддерживаемых вариантах MP4, конечные списки HLS с fMP4
или MPEG-TS. Первый кадр HLS можно увидеть ещё во время загрузки.
Для [завершённых записей HLS в одном файле](docs/screenshots.md#dec28-hls-range)
до 2 МиБ браузер поддерживает переход по времени без повторной загрузки.
Проверены контейнеры MPEG-TS и fMP4 с дорожкой AAC.

Плеер [проверяет время сегментов HLS](docs/screenshots.md#dec28-hls-date)
даже при смене часового пояса в плейлисте. В тесте с локальным сервером
Orbita проиграла эфир до конца и повторила выбранный фрагмент.

Поддерживается часть WebM с VP8, VP9 и Opus. Поддержка любых сайтов
и прямых эфиров пока не подтверждена. В штатную сборку входят
[сертификаты Mozilla и российского НУЦ](docs/native-certificates.md).
Браузер поддерживает TLS 1.2 и 1.3.

| Маршрут в тесте React | Отправка формы с перенаправлением |
| --- | --- |
| ![React 19 на ПК](docs/media/orbita-dec24-motion-react-web-changed.webp) | ![Сохранённое значение](docs/media/orbita-dec24-motion-post-web-result.webp) |

| Веб-плеер Plyr на ПК | Перемотка на телефоне |
| --- | --- |
| ![Плеер в браузере](docs/media/orbita-dec24-prism-pc-player-ready.webp) | ![Переход к кадру](docs/media/orbita-dec24-prism-phone-player-seek-logical.webp) |

[Системный браузер с V8 15.8](docs/browser-v8.md) запускает отдельный
процесс из `v8-engine.orbimg` для каждой подходящей страницы. Штатный
диск, Live USB и Setup [собирают V8 на Linux x86-64](docs/browser-v8.md#автоматическая-сборка-для-live-usb-и-setup)
или принимают готовый файл через `--v8-native` и `ORBITA_V8_NATIVE`. В тесте
[двух вкладок Vue 3.5.13](docs/screenshots.md#dec26-v8-native-tabs)
кнопка в одной вкладке меняет только её счётчик. Для теста нужны
ядро с `v8-browser` и диск со статическим V8. Оба входят в стандартную
сборку x86-64. [Команда js](docs/browser-v8.md#терминал) запускает V8
в собственном процессе и принимает выражение, файл или конвейер.

[Приложение Browser SDK](docs/browser-v8.md#приложение-browser-sdk)
в Orbita тоже использует V8. Для каждого документа ядро открывает
частный канал. [Проверка с React 18.3.1](docs/screenshots.md#dec27-v8-react)
показывает два изменения счётчика с подтверждением от HTTP-сервера.

| Две вкладки Vue | Окно React в приложении SDK |
| --- | --- |
| ![Вторая вкладка после собственного клика](docs/media/orbita-dec26-v8-second-clicked.webp) | ![После второго нажатия число изменилось на 22](docs/media/orbita-dec27-v8-react.webp) |

[Плеер Plyr на V8](docs/screenshots.md#dec28-v8-plyr) воспроизводит
локальный поток H.264/AAC через MediaSource. В госте проверены мини-плеер,
возврат на страницу, перемотка и звук при скорости 1,25×.

Позицию видео можно менять прямо в окне «Картинка в картинке».
Перетащите ползунок и отпустите его. Esc возвращает плеер на страницу
с выбранным кадром. [Проверка на паузе](docs/screenshots.md#dec28-pip-seek).

![Перемотка в мини-плеере](docs/media/orbita-dec28-pip-seek.webp)

[Оконные приложения Linux](docs/linux-commands.md#окна-wayland)
запускаются через `bg --window`. Проверены анимация `weston-simple-shm`,
ресурсы и шрифты [Weston Clickdot](docs/screenshots.md#dec27-clickdot),
щелчки мыши и обработка Esc в самом приложении.

<img src="docs/media/orbita-dec27-clickdot.webp" width="640" alt="Weston Clickdot в окне Orbita">

[Прямой запуск консольных программ Linux и Windows x86-64](docs/compat.md#прямой-запуск-из-терминала)
проверен в одной сессии с диском только из пакетов `hello` и `sysinfo`.
Процессор выполняет код в ring 3, системные вызовы обслуживает ядро Orbita.
[Проверены](docs/screenshots.md#dec26-direct-x64) аргументы, коды выхода и
точные байты вывода трёх запусков. Есть ограничения на формат и функции ОС.

[![Терминал с результатами запуска Linux и Windows](docs/media/orbita-dec26-console-kernel.webp)](docs/screenshots.md#dec26-direct-x64)

[Codex CLI 0.180.0](docs/compat.md#codex-cli-из-выпуска-linux) из выпуска
Linux x86_64-musl запустился без пакета `elf`. После [импорта в ORBIMG](docs/compat.md#импорт-в-orbimg)
команды `--version`, `--help` и `features list` вернули 0 на диске
без исходного Linux-файла. Ядро обслужило до пяти потоков на одном vCPU.
Псевдонимы в PATH создаются в томе процесса. Вход и работа с сервисом
в автономную проверку не входят.

[![Codex CLI в терминале](docs/media/orbita-dec26-codex-image.webp)](docs/screenshots.md#dec26-orbimg)

В экспериментальной сборке [прямого запуска с диска](docs/native-compatibility.md#первое-окно-из-исходного-файла-telegram)
можно выполнить `bg --window /programs/Telegram`. Проверен оригинальный
файл Telegram Desktop 7.5.4 для Linux x86-64. Системные библиотеки
собираются отдельно. Процесс открывает окно и реагирует на щелчок
без предварительной конвертации клиента. Сеть в этом тесте отключена.

В [тесте чтения по запросу](docs/native-compatibility.md#первое-окно-с-чтением-программы-по-запросу)
до первого кадра ядро запросило 100,47 МБ из файла в 279,23 МБ.
Для опыта использован неизменяемый диск стенда.

[![Telegram Desktop с чтением по запросу](docs/media/orbita-dec29-disk-welcome.webp)](docs/screenshots.md#dec29-disk)

[Telegram Desktop 7.5.4](docs/screenshots.md#dec27-telegram-menu)
открывается из меню приложений и командой `bg telegram` на
[подготовленном диске](docs/linux-desktop.md). Сборщик переводит клиент,
помощники и компоновщик в ORBIMG v3, ещё 384 объекта в ORBIMG v4.
В файловой системе этого профиля нет исполняемых файлов ELF. Сохранены
интерфейсы Linux и glibc. Системные вызовы, память и обмен с окном
обслуживает ядро Orbita. В госте x86-64 проверены миниатюра в доке,
форма входа, настройки и закрытие собственной рамки. Enter запускает
официальный клиент Linux без сети. Кнопка [«Открыть с сетью»](docs/screenshots.md#telegram-network)
разрешает исходящий TCP до закрытия процесса. Передача проверена на
изолированном приёмнике. Вход в аккаунт и получение сообщений ещё не проверены.

При первом запуске приложение читается с носителя по команде пользователя.
[Измерения холодного запуска](docs/linux-desktop.md#порядок-запуска)
отдельно показывают время чтения, проверки, появления окна и реакции
на нажатие. До команды запуска для Telegram не создаётся процесс.
Формирование носителя по-прежнему требует сборщика ORBIMG.

| Чтение после нажатия | Первый кадр клиента |
| --- | --- |
| [![Прогресс чтения](docs/media/orbita-dec27-tg-read.webp)](docs/screenshots.md#dec27-file-check-and-first-frame) | [![Telegram Desktop](docs/media/orbita-dec27-tg-screen.webp)](docs/screenshots.md#dec27-file-check-and-first-frame) |

[Доставка уведомления через D-Bus](docs/screenshots.md#dec26-linux-notify)
проверена отдельно с GDBus.

Для небольших [команд Linux и Windows](docs/compat.md) есть
`compat run`. На x86‑64 процессор исполняет их в ring 3. Ядро
обрабатывает обращения Linux x64 и поддерживаемые импорты Win32 и
Win64. Linux-программа устанавливается в формате ORBIMG.
В QEMU проверены `sbase echo`, `gunzip`, `make2compdb.exe` и
[чтение файла из программ обеих разрядностей](docs/screenshots.md).
Из оконных API проверены `MessageBoxW` и отдельный профиль
диалогов Win64. Полного набора Win32 для произвольных установщиков пока нет.

В [двух загрузках с общим диском](docs/screenshots.md#dec30-reboot)
программа Linux создала документ в `/home`, а Win64 после перезапуска
проверил его содержимое и даты. Программный рендеринг, масштаб 100 %.

[![Чтение документа после перезапуска](docs/media/orbita-dec30-reboot-win.webp)](docs/screenshots.md#dec30-reboot)

Для [консольного Win64 с одним потоком](docs/screenshots.md#dec28-static-tls)
проверены статические данные потока при прямом запуске EXE и открытии
преобразованного образа ORBIMG.

Для [небольших приложений Android](docs/apk.md) Orbita
[компилирует методы DEX](docs/apk-native.md) и запускает код в ring 3
на x86‑64 или в EL0 на ARM64. На ARM64 проверены [калькулятор, счётчик
слов и передача PNG из Проводника](docs/screenshots.md#dec27-el0).
В [Tickets](docs/screenshots.md#dec28-android-tickets) на обеих архитектурах
проверены выдача номера, пауза и продолжение после нажатия во время паузы.

На обеих архитектурах [ShareOut передаёт строку в CopyText](docs/apk-share.md#из-shareout-в-copytext)
после выбора адресата. [Снимки отправки, копирования и сохранения](docs/screenshots.md#dec28-share)
сделаны после загрузки без сети.
[TypeNames](docs/screenshots.md#dec28-type-names) получает имена Activity,
Application и строки через `getClass().getName()`. В сборках Orbita для
ARM64 и x86-64 один подписанный APK прошёл пять одинаковых проверок.

В [SessionOwner](docs/screenshots.md#dec28-session-owner) две Activity
разделяют состояние приложения. На ARM64 и x86-64 проверены переходы
между экранами, закрытие сеанса и повторное открытие.

В [LaunchCount](docs/screenshots.md#dec28-launch-count) метод из второго DEX
принимает контекст приложения и меняет счётчик до появления окна.

В [LaunchBase](docs/screenshots.md#dec28-launchbase) обе версии телефона
запускают унаследованные методы `Application` до первого экрана.
Два нажатия на кнопку меняют счётчик прочитанных страниц.

В [«Вложении»](docs/screenshots.md#dec29-document) приложение получает
копию выбранного в OrbitaFS документа. Подтверждены отмена, повторный
выбор и чтение через Android API на ARM64 и x86-64.

В [StepsBase](docs/screenshots.md#dec28-stepsbase) экран счётчика наследует
методы из двух DEX. В Orbita Phone на ARM64 и x86‑64 две записи в журнал
чтения дали одинаковый результат.

Приложения с произвольными JNI-библиотеками пока не поддерживаются.
У [программ Java](docs/java.md) свой встроенный интерпретатор. В «Приложениях» можно посмотреть
запрошенные разрешения, [сверить сертификат и обновить APK](docs/apk-signatures.md).
Поддерживается часть схемы подписи v2. Перед первой установкой сверяйте
отпечаток сертификата с данными разработчика.
В примере [Integer](docs/screenshots.md#dec27-android-integer)
нажатия экранных клавиш вызывают обработчик DEX.
Telegram для Android требует функций, которых пока нет.
[План поддержки Android API](docs/android-native-api.md) связывает функции
приложений с нативными службами Orbita Phone и проверками на APK.

На ARM64 и x86-64 [Hello World Toast 1.4.0](docs/screenshots.md#dec29-toast)
из официального APK показывает собственное сообщение и завершает Activity.
[PNG Info](docs/screenshots.md#dec29-pnginfo) получает один выбранный файл
и записывает отчёт. В обоих тестах Orbita исполняет машинный код приложения
и обслуживает запросы через собственные системные службы.

[![Проверка выбранного PNG](docs/media/orbita-dec29-png-confirmed.webp)](docs/screenshots.md#dec29-pnginfo)

В [StepsMulti](docs/apk-multidex.md#родитель-activity-в-соседнем-файле)
родительский класс из второго DEX задаёт заголовок Reading log,
а дочерний из первого считает прочитанные страницы. На ARM64 и x86-64
[два нажатия изменили счётчик с 0 до 2](docs/screenshots.md#dec28-steps).

<a href="docs/screenshots.md#dec28-steps"><img src="docs/media/orbita-dec28-steps-arm.webp" alt="Reading log на ARM64 после первого нажатия" width="240"> <img src="docs/media/orbita-dec28-steps-x86.webp" alt="Reading log на x86-64 после второго нажатия" width="240"></a>

[«Альбом»](docs/apk-chooser.md) запрашивает фотографию и камеру через
`Intent.createChooser`. На [двух архитектурах](docs/screenshots.md#dec28-album)
проверены отказ, повторный запрос и возврат миниатюры после подтверждения.

<a href="docs/screenshots.md#dec28-album"><img src="docs/media/orbita-dec28-album-arm-live.webp" alt="Видоискатель Orbita на ARM64" width="208"> <img src="docs/media/orbita-dec28-album-x86-result.webp" alt="Снимок в приложении на x86-64" width="208"></a>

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

В режиме Software/GOP нажмите **Ctrl+Shift+F12** и выделите область
мышью. Снимок можно открыть из истории уведомлений даже в режиме
«Не беспокоить». На обычном рабочем столе и в установленной системе
кнопка «Сохранить» запишет полноразмерный PNG. В Live USB и деморежиме
Setup доступны копирование в память и просмотр.

[Проверка выделения, открытия и PNG](docs/screenshots.md#dec28-capturelarge).

![Открытие снимка в истории уведомлений](docs/media/orbita-dec28-capture-ap.webp)

В разделе «Звук» теперь можно отдельно приглушить запущенное
приложение или отключить его звук, сохранив настройки остальных окон.
[Управление микшером и проверка драйвера](docs/screenshots.md#dec28-mixapp).

![Уровень отдельного плеера и канала видео](docs/media/orbita-dec28-mixer-client.webp)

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

[Восстановление главного экрана после смены разрешения](docs/screenshots.md#dec28-displays-restore)

<img src="docs/media/orbita-dec28-heads-map.webp" width="640" alt="Второй монитор слева от основного перед сменой их ролей">

Если драйвер отклонил откат пробной схемы, [повторить возврат](docs/screenshots.md#dec28-display-cancel)
можно кнопкой «Вернуть», клавишей Escape или командой `display cancel`.

[Кадры Vulkan/Venus](docs/screenshots.md#dec24-vulkan) ·
[Запуск в Orbita VM](docs/vm.md#ускорение-рабочего-стола) ·
[Устройство рендера](docs/drivers/virtio-gpu-backends.md)

<img src="docs/media/orbita-dec24-vulkan-launcher.webp" alt="Меню приложений Orbita, Vulkan через Mesa llvmpipe в QEMU, 1280×800, масштаб 1×" width="100%">

[Нативные приложения Rust std и асинхронный рендер](docs/desktop-runtime.md)
· [Процессы на разных ядрах](docs/parallel-apps.md)
· [Оконный SDK](docs/sdk-ui.md) · [Разметка](docs/ui-layout.md)
· [Настройка рабочего стола](docs/shell-design.md)
· [Условия проверки](docs/screenshots.md)

[Вкладки системного браузера](docs/browser-v8.md) выполняют JavaScript
в отдельных процессах V8. F12 открывает инспектор. Проверены остановка
в исходнике ES-модуля, [вход в функцию и возврат с просмотром переменных](docs/screenshots.md#dec27-v8-calls),
продолжение исполнения и два
одновременно открытых документа Vue. Выбор Servo из меню удалён.
[Старые измерения Servo](docs/browser-servo.md) относятся к предыдущей
реализации. Воспроизведение YouTube и Twitch в текущем браузере ещё
предстоит подтвердить.

| Исходники и остановка | Стек вызовов |
| --- | --- |
| ![Остановка в модуле V8](docs/media/orbita-dec27-v8-stop.webp) | ![Проверка стека в V8](docs/media/orbita-dec27-v8-stack.webp) |

[Первое отображение статьи со стилями](docs/sdk-browser.md#первое-отображение-статьи)
в трёх прогонах локального теста с отложенным на 1,5 с скриптом ускорилось
с 1675 до 121 мс по медиане. Время обновления страницы самим скриптом
в первом запуске выросло с 1675 до 2088 мс.

![Встроенный браузер до получения отложенного скрипта, GOP 1920×1080, 100%](docs/media/orbita-first-article.png)

![Чтение пикселей Canvas 2D в системном браузере при 100%, GOP](docs/media/orbita-browser-canvas.png)

При перетаскивании видны миниатюра, количество выбранных объектов
и папка назначения. В разделе «Сеть» показываются состояние адаптера,
адрес и шлюз. Четыре дублирующих окна перенесены в [примеры SDK](examples/sdk-demos).
**F10** открывает меню приложений и системы с клавиатуры.
Команда [`prefs`](docs/scripting.md#настройки-текущего-рабочего-стола-из-сценария) читает и меняет 19 параметров, включая громкость и уведомления. [Пример в терминале](docs/media/orbita-prefs-terminal.png).

| Перенос двух файлов | Настройки сети |
| --- | --- |
| ![Документы как папка назначения](docs/media/orbita-drag-preview.png) | ![Параметры Ethernet в настройках](docs/media/orbita-network-settings.png) |

Разворачивание по **F11** переносит управление окном в верхнюю панель.
В браузере остаётся одна строка инструментов. Всплывающие меню сохраняют
контраст над страницами и обоями. [Параметры оформления](docs/shell-design.md#панель-и-меню).

| Загрузка с движущейся планетой | Развёрнутое окно браузера |
| --- | --- |
| ![Загрузка Orbita в QEMU](docs/media/orbita-boot-planet.png) | ![Светлая тема, браузер после F11](docs/media/orbita-panel-browser.png) |

QEMU WHPX, 4 vCPU, 1 ГиБ, UEFI GOP, 1920×1080, масштаб 100%.

![Рабочий стол Orbita с шестью приложениями, обоями Lagoon и открытой фотографией Alpine](docs/media/desktop-six-lagoon.png)

QEMU WHPX, 4 vCPU, 512 МиБ, UEFI GOP, 1920×1080, масштаб 100%.
Во время [замера](docs/render-performance.md) два фоновых процесса читали файлы.

Из меню открываются отдельные процессы [Терминала, Редактора,
Проводника и Настроек](docs/ui-workspaces.md). Команда `bg video` запускает
плеер с коротким MP4 (H.264 и AAC). Пробел ставит его на паузу, стрелки
перематывают на пять секунд, M выключает звук. Для звука в QEMU нужен
AC’97, он включён в `scripts/qemu-run.cmd`. Фото можно открыть
двойным щелчком в Проводнике. [Форматы и ограничения](docs/media-apps.md).
[Звук запуска](docs/media/orbita-startup.wav) записан с выхода AC’97 в QEMU.

| Видеоплеер | Фотография |
| --- | --- |
| ![Плеер со скоростью 1,25×](docs/media/orbita-video-speed.png) | ![Увеличенный фрагмент Alpine.png и меню](docs/media/orbita-photo-zoom.png) |

В плеере можно выбрать скорость, перетащить ползунок воспроизведения
или перейти на один кадр вперёд или назад. При просмотре фото пробел
увеличивает центр вдвое или возвращает весь снимок. Shift+F10 открывает меню.
В [Терминале](docs/terminal.md) Ctrl+F ищет по выводу, а стрелка вправо
принимает подсказку из истории.

| Терминал | Формы браузера |
| --- | --- |
| ![Поиск по выводу](docs/media/orbita-terminal-find.png) | ![Выбор маршрута](docs/media/orbita-usb-forms.png) |

[Галерея обоев](docs/media/orbita-wallpaper-gallery.png) · [Просмотр SVG](docs/media/orbita-image-svg.png) · [Просмотр ICO](docs/media/orbita-image-ico.png)

| Рассвет | Кольца | Лагуна |
| --- | --- | --- |
| ![Рассвет](docs/media/orbita-wallpaper-dawn.png) | ![Кольца](docs/media/orbita-wallpaper-orbit.png) | ![Лагуна](docs/media/orbita-wallpaper-lagoon.png) |

Рабочий стол показывает файлы из `/home/user`. Перетащите файл или папку
в Проводник или на рабочий стол. Esc отменяет перенос. Положение значков
на рабочем столе сохраняется до завершения сеанса.

| Перенос папки | Калькулятор с фиксированным размером |
| --- | --- |
| ![Перенос](docs/media/orbita-drag.png) | ![Калькулятор](docs/media/orbita-calculator-fixed.png) |

[Браузер на SDK](docs/sdk-browser.md) открывает HTTP и HTTPS в отдельном процессе.
Введите `bg browser`, нажмите Ctrl+L и укажите адрес. F12 открывает
[инструменты разработчика](docs/browser-devtools.md). Ctrl+Shift+J открывает консоль.
Разметка страницы, изображения, TLS и JavaScript обрабатываются внутри Orbita.

[Журнал новой вкладки](docs/screenshots.md#dec28-tools-home) можно открыть
до перехода. Нажмите F12, введите адрес и переключайте группы клавишей F6.

Во [вкладке «Сеть»](docs/screenshots.md#dec28-devtools-network) можно найти
ответы по коду, методу и типу, сравнить размеры и сохранить выбранные строки.

<img src="docs/media/orbita-dec28-network-size.webp" width="640" alt="Сортировка ответов Fetch по размеру в браузере Orbita">

| Страницы в Orbita | Инструменты разработчика и React |
| --- | --- |
| ![Браузер с внешними стилями и карточками](docs/media/orbita-browser-styles.png) | ![Консоль с ошибкой и сообщениями страницы](docs/media/orbita-browser-console.png) |
| ![Страница с изображением и ссылкой](docs/media/orbita-browser-live.png) | ![Дерево элементов страницы](docs/media/orbita-inspector-live.png) |
| ![Главная страница Google по HTTPS](docs/media/orbita-google.png) | ![Компонент React 18 в Orbita](docs/media/orbita-react.png) |

[Меню элементов SDK](docs/media/orbita-menu.png) ·
[Версии проектов в терминале](docs/media/orbita-ports.png) ·
[Проверка 20 исходных файлов](docs/media/orbita-ports-sources.png) ·
[Сборка модулей Node.js в госте](docs/media/orbita-ports-node-libs.png) ·
[Что уже работает](docs/web-ports.md)

Шесть приложений в одной сессии QEMU, Software/GOP, 1920×1080, масштаб 1×.
Приложения выполняют код на разных ядрах, а свободные ядра помогают
перерисовывать окна. Команда `jobs` показывает PID и процессор.
После переключения темы окна сохраняют своё состояние.

| Тёмная тема | Светлая тема |
| --- | --- |
| ![Шесть окон SDK в тёмной теме](docs/media/orbita-parallel-dark.png) | ![Те же окна после смены темы](docs/media/orbita-parallel-light.png) |

В терминале Orbita выполните `ui edit calculator`, затем
`edit /home/user/ui/apps/calculator/style.css`. Изменения применяются
при сохранении. Команда `ui reset calculator` вернёт исходное оформление.

В Проводнике нажмите «Все функции», в Настройках — «Язык и ввод».
Оба окна используют тот же SDK. Их оформление доступно через
`ui edit explorer` и `ui edit settings-panel`. Кадры QEMU Software/GOP,
1920×1080, масштаб 1×, после команды `lang en`.

| Сведения о папке | Язык и ввод |
| --- | --- |
| ![Корень в полном Проводнике](docs/media/orbita-sdk-explorer.png) | ![Настройки языка и раскладки](docs/media/orbita-sdk-settings.png) |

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

### Проверки рабочего стола за 21–23 декабря 2026

| Проверка | Результат |
| --- | --- |
| Тесты на хосте | В рабочей области прошли **1246** тестов и примеров Rust, 13 пропущены. Дополнительно прошли 79 тестов скриптов. Приложения проверяются отдельно, включая 110 тестов среды ELF и 145 тестов браузера. |
| Сборка и доставка | **13/13** штатных пакетов, включая компилятор, браузер и [Paint](docs/paint.md). Тестовые пакеты собираются отдельно. |
| Live USB | После холодной загрузки с одной виртуальной флешки восстановлены программа, светлая тема, «Лагуна» и размер курсора. При замене флешки точной копией запись остановлена. После входа в ядро на виртуальных SATA, NVMe и virtio-blk отсутствовали чтения, записи и сбросы буферов. Контрольные суммы совпали до и после. |
| [Архив тестов ELF x86‑64](docs/elf-runtime.md) | QuickJS, Node.js 22.24.0 с V8 12.4 и Bun 1.5.0 выполнили команды. Проверены Promise, таймер, асинхронное чтение, два одновременных соединения TCP в Node.js, локальные сокеты и пересборка TinyCC из исходников. Установка Node.js и Bun по HTTPS проверена внутри гостя. Chromium вывел версию. [Servo отрисовал страницу со скриптом и стилями](docs/browser-servo.md) и открыл внешнюю страницу по HTTPS. |
| [Инструменты в гостевой ОС](docs/elf-runtime.md#проверка-инструментов-разработки) | GCC, G++ и rustc скомпилировали и запустили программы на C, C++17 и Rust. Проверены Make, Python 3 и Ninja. [Cargo собрал проект](docs/elf-runtime.md#сборка-проекта-в-гостевой-ос-через-cargo) с локальной зависимостью и `build.rs` за 17,70 с. Результат выполнения — 42. Для Zed 1.33.0 проверены версия, справка и `--system-specs` с 2,5 ГиБ. Графический сеанс ещё не запущен. |
| Нативная компиляция | [Компилятор части C](docs/native-compiler.md) собрал рекурсивную программу в ORBEXEC. Запуск в ring 3 вернул 0. Одно выделение 24 МиБ прошло проверку всех 6144 страниц. |
| Окна и файлы | [Перетаскивание в Проводнике](docs/explorer.md), фиксированное окно Калькулятора, открытие SVG и ICO, [новые обои](docs/wallpaper-png.md). |
| Перетаскивание одного из шести окон при двух фоновых чтениях по 64 КиБ | При горизонтальном перемещении **817/821** кадров в 1920×1080 и **817/820** в 3440×1440 уложились в 16,67 мс. p95 времени отрисовки — 3,64 и 5,49 мс соответственно. |
| Смена темы под той же нагрузкой | При диагональном перетаскивании в 3440×1440 медиана отклика на четыре переключения снизилась с 36,26 до 19,50 мс. В этом интервале **46/590** кадров превысили бюджет. Стабильные 60 Гц пока не достигнуты. [Условия и результаты семи прогонов](docs/render-performance.md#whpx-с-рабочими-приложениями-и-переключением-во-время-движения). |
| Видео и звук | В QEMU декодированы **240** кадров H.264 размером 640×360 и 192 000 отсчётов AAC. Записан выход AC’97. Проверены пауза, перемотка, скорость и громкость. [Условия и ограничения](docs/media-apps.md). |
| Сеть | При загрузке по 1 МиБ с локального HTTP-сервера медиана времени получения документа снизилась со 172,5 до 94 мс. [Все 12 проверок объёма и последнего скрипта](docs/drivers/e1000.md) прошли. |
| Веб | В госте Google вернул HTML по HTTPS за 1,71 с, обработано 11 сценариев. ReactDOM 18.3.1 обработал щелчок и запрос через `fetch`. YouTube отвечает на запрос, воспроизведение и полноценный интерфейс сайта пока недоступны. [Браузер](docs/sdk-browser.md). |
| SDK | [Меню для элементов](docs/sdk-ui.md) с иконками, действиями, ПКМ и Shift+F10. Разметка и стили редактируются отдельно от обработчиков. |

Условия замера — QEMU WHPX, 4 vCPU, 512 МиБ (Live USB — 768 МиБ), GOP 1920×1080 при 100% и 3440×1440 при 150%.
Кадры выводятся по мере изменений. Эти короткие измерения не гарантируют
стабильные 60 FPS при другой нагрузке или на физическом дисплее.

| Подсистема | Проверенное состояние |
|---|---|
| Загрузка | x86-64 UEFI/QEMU; загрузка с 512 МиБ и 1024 МиБ проверена на моделях CPU qemu64 и Nehalem. Это не тесты физических ПК. |
| Интерфейс | Настраиваемые оболочка и приложения. На QEMU проверены GOP, VirtIO 2D, VirGL и [Vulkan через Venus](docs/drivers/virtio-gpu-backends.md#проверка-в-qemu). В последнем случае интерфейс вычисляет Vulkan, вывод идёт через ресурс VirGL. Оба графических режима проверены с Mesa на CPU. Производительность физической видеокарты пока не измерялась. |
| Приложения | Нативные Rust-приложения собираются в ORBEXEC и доставляются в FAT-образе. В QEMU проверены примеры hello и sysinfo в ring 3, чтение/запись файла и изоляция сбоя процесса. SDK использует версионированный ABI Orbita. |
| Сеть и устройства | В QEMU проверены AHCI, PS/2, virtio-tablet, e1000, [AC’97](docs/drivers/ac97.md), DHCP и TCP. [HTTP-сервер](docs/server.md) встроен в ядро. Клиент [HTTPS с TLS 1.3](docs/server.md#https) проверен в локальной сети QEMU с тестовым сертификатом. Отдельный серверный профиль работает без GOP и управляется через COM1. |
| Диск и оболочка | OrbitaFS, чтение FAT и доставка пакетов, встроенный shell с ветвлениями, функциями, переменными, пайпами и перенаправлениями. |

**Ограничения.** Поддержка физического оборудования, USB и звука
зависит от контроллера. [Профили ORBIMG и PE](docs/compat.md) проверены на
выбранных консольных программах. Произвольные графические приложения
Linux и Windows требуют дополнительных API. Мобильный образ для ARM64
предназначен для QEMU virt. Обычный установочный образ Android он не заменяет.

Несколько ядер могут выполнять отдельные процессы и задачи отрисовки.
Основной процессор по-прежнему отвечает за общие метаданные и запись
на диск. Серверный профиль работает без GOP и графики. Аргумент QEMU
`-display none` сам по себе только скрывает окно эмулятора.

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
| Компиляция внутри Orbita | `███░░░░░░░` **33% · 3/9** | [Поддерживаемые подмножества C, C++17 и Rust](docs/native-compiler.md) проверены от исходного файла до запуска ORBEXEC. Проверка каждой программы не означает полной поддержки языка. |
| Приоритетные Rust-крейты | `████████░░` **80% · 4/5** | [Serde + Postcard](docs/rust-crate-ports.md) проверены в профилях `no_std + alloc` и upstream `std`; `serde_json` подтверждён с `std`. Rayon 1.12.0: два разных worker ID рассчитали непересекающиеся строки матрицы 8×8 с точным совпадением последовательного результата ([main 1032999, QEMU](https://github.com/Nopass0/orbita/actions/runs/51793567004/job/160124368870)). Это не доказательство физического SMP. wgpu в госте не проверен. |
| Выбранные консольные программы | **2/2 тестовых профиля** | [ORBIMG и PE32+](docs/compat.md) проверены на ограниченном наборе команд. Для [Linux с библиотеками](docs/linux-commands.md) пакет готовит сборщик. [Node.js и Bun](docs/elf-runtime.md) проверялись в предыдущей реализации. |
| Полная сборка веб-платформ внутри Orbita | `░░░░░░░░░░` **0/5** | [Статус Node.js, Bun, Servo, V8 и Chromium](docs/web-ports.md). Отдельно проверены запуск бинарных выпусков в ELF-среде и сборка модулей `path`, `querystring`, `punycode` для QuickJS. Работает [каталог исходников](docs/ports-catalog.md). Из [дерева Node.js 22.24.0](docs/elf-runtime.md#подготовка-nodejs-из-официального-архива) внутри Orbita собраны четыре библиотеки, включая `v8_libbase`. [Собственная оболочка сборки](docs/elf-runtime.md#команды-сборки-orbita) выполнила 48 шагов Ninja и запустила скомпонованную проверку. |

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
| **C libc Orbita** | Собственный freestanding C SDK: память и строки, `ctype` в локали C, целочисленный и дробный разбор, сортировка, куча, календарные функции и часть `stdio`. `FILE*` умеет буферизованное чтение, позиционирование при чтении, последовательную запись, append и части `printf`/`scanf`. Есть широкие строки, кооперативные потоки C11, атомики и `clock_gettime(CLOCK_MONOTONIC)` с шагом в миллисекунду. В исходниках добавлены адаптеры `<unistd.h>` для дескрипторов и `<dirent.h>` для обхода каталогов; `access`/`faccessat` проверяют mode-биты, real/effective uid/gid (`AT_EACCESS`), ACL, root и `CAP_DAC_OVERRIDE`; `fstatat`/`fchmodat` поддерживают `AT_EMPTY_PATH`. `time()`, C11 `timespec_get(TIME_UTC)` и `clock_gettime(CLOCK_REALTIME)` читают RTC с шагом в секунду; на старом ядре возвращают ошибку. `clock_getres` и C23 `timespec_getres(TIME_UTC)` возвращают шаг источника без чтения часов (для `TIME_UTC` — 1 секунда, не точность RTC). [`sleep`](docs/ports-c.md#posix-адаптеры-unistdh) возвращает неподтверждённый остаток вместо ложного успеха при остановке часов. В QEMU ring 3 проверены отдельные сценарии C/C++, в том числе атомики и права доступа. | Нет полной C11/POSIX-совместимости, записи с произвольным позиционированием через `FILE*`, интерактивного ввода через C `stdio` или ABI glibc/musl. `access` не проверяет дополнительные группы (используется один gid), а ACL читаются через Orbita VFS, не Linux ABI. `dirent` читает снимок списка и пропускает `.` и `..`. Цель C++ STL — libc++ (LLVM libc++); текущий freestanding-срез не считается STL, совместимый заголовок атомиков не заменяет C++ `std::atomic`. |
| **Математический слой (libm)** | Собственные реализации `<math.h>`: IEEE-754 округление и классификация, `sqrt`, `fmod`, `exp`/`log`/`pow`, тригонометрия и гиперболические функции. На x86-64 задействованы SSE/x87, для ELF `long double` — 80-битный x87. Также есть подмножества `<fenv.h>` и C `<complex.h>` на `double _Complex`. | Это не полный libm: покрытие функций и диапазонов ограничено; нет полного набора комплексных вариантов и C++ `<complex>`. Хостовая точность ниже относится только к проверенному набору входов. |
| **Upstream Rust `std`** | `pack-std` собирает настоящий `libstd` из закреплённого `rust-src` с платформенным слоем Orbita и упаковывает обычный `fn main()` в ORBEXEC. В госте проверены вывод, коллекции, файловый I/O и каталоги (в том числе абсолютный результат `canonicalize`), `SystemTime` от RTC, потоки и синхронизация. В том же сценарии прошли локальные окружение и cwd процесса, запуск дочернего пакета, файловые блокировки, TCP/UDP и IPv4 multicast. Часть математических методов Rust использует тот же C SDK. | Приложения собираются на хосте. Начальная куча от 1 до 12 МиБ, код и статические данные до 14 МиБ. В ring 3 она может расти по мере выделения страниц. Для Rust `stdin` доступен блокирующий опрос PS/2 с ASCII, полноценного TTY пока нет. Файловые блокировки покрывают часть POSIX. В браузере проверены внешние DNS и HTTPS через rustls. Поддержка IPv6 в этом сценарии не проверена. |

До исправления CI хостовые проверки GCC на [исходном срезе `00a74e2`](https://github.com/Nopass0/orbita/commit/00a74e29f3580341d8468c432427fbeae5dc50d5) дали: 302 328 точных
сравнений математического ядра, 98 598 сравнений компонентов комплексных
результатов, максимум **3 ULP** на 5 025 входах для 23 функций
`long double` и **2 ULP** на 20 027 входах для 16 трансцендентных функций.
ULP здесь измеряет отклонение в шагах представления числа, а не скорость.
Отдельно на хосте прошли 35 модульных тестов OrbitaFS и 74 сетевых теста.
Ни эти прогоны, ни сборку пакетов не засчитываем как гостевые тесты.

**Отдельная проверка от 24 декабря 2026.** На `main@eeae1aa` [сценарий
upstream Rust std в QEMU](https://github.com/Nopass0/orbita/actions/runs/51654096563/job/159671509133)
прошёл в ring 3: обычный `std-demo` и `std-libraries` завершились с кодом 0;
проверены stdin, потоки и синхронизация, файловые операции, часы, SHA-256,
TCP/UDP IPv4 и IPv6 (включая loopback/multicast), DNS и рост/освобождение
кучи. Отдельная программа `std-exit` вернула ожидаемый код 37.
[Сохранённый гостевой журнал](https://github.com/Nopass0/orbita/actions/runs/51654096563/artifacts/17796740826)
подтверждает эту проверку. Тот же шаг прошёл на [`main@7b67680`](https://github.com/Nopass0/orbita/actions/runs/51656440205/job/159679092647),
[`main@d46d3cb`](https://github.com/Nopass0/orbita/actions/runs/51658168598/job/159685837033)
и [`main@e744e89`](https://github.com/Nopass0/orbita/actions/runs/51660121223/job/159691945276).
В этих CI следующий сценарий C/C++ не прошёл, поэтому общий CI не считаем
зелёным и не меняем баллы шкал. Это хостовая
кросс-сборка и гостевой запуск, не нативный Cargo в самой Orbita и не полный
набор тестов стандартной библиотеки. Математические цифры выше относятся
к прежнему зафиксированному срезу, а не к новому гостевому прогону.

**Более свежий исходный срез [`main@637845a`](https://github.com/Nopass0/orbita/commit/637845a5d7ea259e7f57848216dda8b42aadb33a).**
C SDK содержит `getrandom` и `getentropy` через системный генератор Orbita,
а временный freestanding C++ `random_device` использует `getentropy`.
Запрос `getentropy` ограничен 256 байтами; для больших запросов
`getrandom` необходимо учитывать короткий результат. Хостовый тест
`tests/ports/entropy-host.c` проверяет 74 280 сочетаний размеров,
допустимых флагов и ответов транспорта: точные байты, короткое
чтение, errno и неизменность границ буфера. Это проверка
контракта C SDK с подставным транспортом, не измерение энтропии. В [точном гостевом
CI этого среза](https://github.com/Nopass0/orbita/actions/runs/51661652910/job/159696214420)
прошли upstream Rust std, C/C++ с точными байтами, курсорами append, EOF,
восстановлением количества дескрипторов, обычным и быстрым завершением
процессов. Проверка `getrandom`/`getentropy`/`random_device` подтвердила
поведение при недоступном источнике энтропии, а не успешное получение
случайных байтов. [Live USB](https://github.com/Nopass0/orbita/actions/runs/51661652910/job/159696214484)
подтвердил калькулятор и signed FS в ring 3, хэши всех четырёх тестовых
дисков неизменны. Общий CI остаётся красным: `tab.txt` содержит неверную
команду вместо ожидаемых байтов; ARM64 named peripherals тоже не прошли.
Это не полная POSIX/libc++ совместимость, криптографическая проверка или
поддержка физического оборудования; баллы шкал не меняются.

**Точный зелёный `main@d4cb10b` от 24 декабря.** [CI 11/11](https://github.com/Nopass0/orbita/actions/runs/51666252501);
[гостевой журнал](https://github.com/Nopass0/orbita/actions/runs/51666252501/artifacts/17802716503)
подтверждает `std-demo` и `std-libraries` (код 0), `std-exit` (37),
`std-abort` (134). В ring 3 проверены заполнение буферов через системный
RNG и `getrandom` и отсутствие изменений при неверных запросах; это
отдельный успешный сценарий Rust std и не подтверждение криптографического
качества источника или успешного C-вызова в прежней пробе. Подтверждены
Rayon 1.12.0 (два разных worker ID, сумма и порядок 1024 квадратов),
Itertools, Tokio 1.54.1 (двухпоточный runtime, таймер, канал и файл), Serde,
Clap и Chrono. Не заявляем сетевой Tokio, нативную компиляцию Cargo в госте,
параллельную работу на разных физических ядрах или wgpu в Orbita.
Тесты C/C++ и рабочего стола, включая точные байты файла и Tab, также прошли.
Live USB подтвердил отключение записи на внутренние SATA/NVMe; в этом
срезе предусмотрен отдельный сохраняемый профиль на USB, не строгий RAM-only.

[Контракты C и libm](docs/ports-c.md) ·
[Сборка и ограничения Rust std](docs/rust-std.md) ·
[История тестов и отдельных реализаций](docs/stages/stage-i-packages.md).

[Замеры первого выбора PNG и кадр QEMU](docs/graphics.md#softwaregop-пропуск-невидимого-центра-блика).

[Как сменить и сохранить фон рабочего стола](docs/wallpaper-png.md#сохранение-фона) ·
[Живые обои: видео и статус эксперимента](https://github.com/Nopass0/orbita/pull/44). В основной ветке они пока не включены.

## Быстрый запуск

**После `git pull`** закройте прежнее окно QEMU. В корне репозитория
пересоберите и запустите нужный профиль. Для ПК выполните

```sh
cargo run --locked -p orbita-vm -- build-run qemu 4 768 32
```

Для [телефона и других вариантов запуска](docs/vm.md#обновление-после-git-pull)
выберите профиль в команде. `run` открывает готовый образ, `build-run`
сначала обновляет его. Оба режима используют временный диск.

### Тестовая флешка

[Orbita Setup](docs/setup.md) для UEFI x64 предлагает деморежим в ОЗУ
или установку на отдельный пустой SATA-диск. Сборка `python scripts/build-setup.py`
создаёт образ и комплект для пустой USB-флешки FAT32. См. [проверенные
экраны и ограничения](docs/setup.md). Установка на диск с существующей ОС
или данными не поддерживается.

Для пробной загрузки на ПК с сохранением данных предусмотрена [Orbita Live USB](docs/live-usb.md).
Команда `dmx live` создаёт `dist/Orbita-Live-USB.zip` с образом и утилитой
PowerShell. Нужен x86-64 UEFI. Live загружается без драйверов внутренних
дисков и хранит данные на загрузочной флешке в `ORBITA.DAT`. Все 13 штатных пакетов
встроены в EFI. Поддерживаются [USB-клавиатура, мышь и один уровень хаба](docs/usb-hid.md).

Проверьте `usb status` перед работой. В режиме `RAM only` данные пропадут
при перезагрузке. Перед извлечением выполните `usb eject` и дождитесь подтверждения.
Проверено в QEMU с отключённым PS/2. Испытаний на физическом ПК пока не было.

| Ввод через USB-хаб | Повторная загрузка с тем же профилем |
| --- | --- |
| ![USB-устройства](docs/media/orbita-usb-inventory.png) | ![Сохранённая программа, тема и обои](docs/media/orbita-usb-restart.png) |

```powershell
dmx live
.\dist\Orbita-Live\Orbita-USB.ps1
```

Эти команды собирают образ и показывают съёмные тома. Перед записью
изучите [ограничения и проверку выбора USB](docs/live-usb.md).
Форматирование удаляет всё с выбранного раздела флешки.


### Разработка в QEMU

Обычная сборка предназначена для тестовых образов дисков. При ошибке
монтирования она продолжает работу в RAM, оставляя диск без записи.
[Как создать пустой том OrbitaFS](docs/vm.md#volumes). Старые ядра до
этой правки могут форматировать диск при ошибке. Не передавайте
физические накопители в QEMU. Для тестового ПК используйте Live USB.

Для запуска VM нужны Rust nightly, QEMU, OVMF и
[dev_manager (dm)](https://github.com/Nopass0/dev_manager).

Для команд сборки и запуска также нужен Python 3. В Windows проверьте
`python --version` в том же терминале, откуда запускаете `dmx run`:
внешние скрипты `dm-build.cmd`, `qemu-run.cmd` и `dmx live` вызывают
именно `python` из PATH. Поиск интерпретатора через `PYTHON` или
`py -3` внутри упаковщика `pack-std` (в том числе из `pack-all --std-smoke`)
не заменяет эту зависимость внешних скриптов.

```bash
dmx run         # все приложения, ядро, ESP, прошивка и один запуск QEMU
dm build        # только сборка
dm start        # запуск с перезапуском при изменениях
```

При сборке через `dm build`, `dmx run` и `dmx live` тяжёлые этапы идут
по очереди. По умолчанию Cargo запускает одно или два задания. В Windows
сборка имеет пониженный приоритет и общий [лимит памяти](docs/build.md)
для всех компиляторов. Пиковый расход отображается в журнале.
Если параллельно открыто много программ, можно задать в PowerShell
`$env:ORBITA_BUILD_MB="2048"` и запустить `dmx run`. При таком бюджете
по умолчанию используется одно задание. В [замере повторной сборки](docs/build.md#повторная-сборка)
неизменённые пакеты позволили переиспользовать ядро Live.

На Windows для сборки браузера нужен Clang из LLVM. Скрипт запуска выбирает
`-cpu max`, чтобы браузеру был доступен RDRAND для TLS. Встроенный плеер
использует эмулируемую AC’97. `dist/orbita-pkg.img` содержит комплект приложений.

В терминале гостя можно выполнить выражение и проверить каталог портов.

```sh
js -e '6 * 7'
cc --memory
cc --demo
run demo.orbexec
ports list
ports check node
jobs
ports --wait get v8
ports --wait source all
ports verify all
ports --wait build node-libs --offline
ports test node-libs
js --node-libs -e 'require("querystring").parse("ok=42").ok'
```

`ports check`, `ports get`, `ports source` и `ports build` работают в фоне на рабочем столе. `jobs`
показывает результат, `--wait` ждёт окончания операции для скриптов.
`ports get` сохраняет файлы с версией и описанием проекта. Сборка этих
пяти проектов внутри гостя остаётся в разработке. Отдельная команда
`ports source all` скачивает 20 файлов из закреплённых ревизий.
`ports build node-libs --offline` собирает из них `path`, `querystring`
и `punycode` для команды `js`. Последняя команда выводит 42.

Без dm можно отдельно собрать ядро и упаковать приложения. Используй
`cargo kernel`: это алиас проекта с собственным x86-64 UEFI-таргетом,
а не просто стандартный x86_64-unknown-uefi.

```bash
cargo kernel
cargo run --release -p orbita-build -- pack-all
```

Для первого `pack-all` нужны Python 3.11+, GCC 14 с поддержкой C++20,
статические библиотеки и Linux x86-64. Для Windows или автономной
сборки можно заранее указать путь к готовому `v8-engine.orbimg`
в переменной `ORBITA_V8_NATIVE`. [Версии инструментов и кэш](docs/browser-v8.md).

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
