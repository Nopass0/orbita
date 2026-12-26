# Галерея Orbita OS

<a id="dec26-paint"></a>

### Рисование в окне приложения Orbita Paint

QEMU TCG q35, 3 vCPU, 1024 МиБ, GOP, программная отрисовка,
1920 × 1080 при 100 %. Контур гор нарисован движениями
виртуального графического планшета поверх второго слоя с солнцем.
Тест проверил пиксели двух вершин, заливку, отмену, повтор и скрытие
слоя. В предыдущем прогоне под нагрузкой оставались только две
крайние точки. Очередь событий во время захвата указателя
сохраняет промежуточные точки до заполнения буфера.

![Горы и закат в двух слоях](media/orbita-dec26-paint.webp)

<a id="dec26-setup-v8"></a>

### Установка автономной сборки с V8 и запуск без USB

QEMU TCG q35, 3 vCPU, 1200 МиБ, OVMF, программное рисование
в GOP. Слева мастер при 1280 × 800 с автоматическим масштабом 128 %.
Он обнаружил данные на выбранном диске и завершился без записи.
Справа отдельный запуск после [установки на пустой диск](setup.md)
с новой NVRAM, без USB. После входа запущен терминал, 1920 × 1080,
масштаб 100 %. В этом прогоне проверялись только виртуальные носители.

<img src="media/orbita-dec26-setup-occupied-v8.webp" width="46%" alt="Отказ записи на занятый диск"> <img src="media/orbita-dec26-setup-boot-v8.webp" width="52%" alt="Терминал установленной Orbita">

<a id="dec26-v8-modules"></a>

### ES-модули и Vue 3.5.13 внутри V8 15.8

Скриншот получен в Orbita, QEMU TCG q35, 2 vCPU, 3072 МиБ, GOP,
программная отрисовка 1920 × 1080 при 100 %. Локальный сервер принял
по одному запросу на три зависимости. После [проверки графа](browser-v8.md#es-модули-в-автономном-процессе)
он получил 41 и затем 42. Первое появление элемента подтверждено
через 11 582 мс от запроса страницы, ответ на клик через 864 мс.

![Счётчик после импорта, выполнения и нажатия](media/orbita-dec26-v8-esm.webp)

<a id="dec26-live-v8"></a>

### Автономная поставка Live USB и мобильная вкладка

Слева — [Orbita Live USB](live-usb.md#автономный-движок-для-live-usb),
QEMU TCG q35, 2048 МиБ, GOP, программная отрисовка, 1920 × 1080,
масштаб 100 %. После проверки калькулятора запущен подписанный пакет
`hello`. Проверки записи в домашнюю папку, чтения и возврата в терминал
прошли. Хеши тестовых SATA и NVMe остались прежними.

Справа — отдельная сборка `phone,test-kit,v8-browser`, портретный
экран virtio-gpu 480 × 1040, масштаб 100 %, программная отрисовка.
Запуск из образа с приложениями, касание и ответы 41 и 42 проверены
в QEMU TCG с выделенными для эмулятора ядрами хоста. При параллельной
компиляции в предыдущем запуске задача завершилась с кодом 125.

| Live USB | Мобильный браузер |
| --- | --- |
| ![Запуск калькулятора и hello](media/orbita-dec26-live-v8-files.webp) | <img src="media/orbita-dec26-phone-v8.webp" width="216" alt="Вкладка Vue после касания"> |

<a id="dec26-v8-native-tabs"></a>

### Независимые процессы V8 в двух вкладках

Кадры получены в настольной Orbita на QEMU TCG q35, 2 vCPU,
3072 МиБ, программный вывод через GOP, 1920 × 1080, масштаб 100 %.
В [тесте с Vue 3.5.13](browser-v8.md#процесс-v8-и-вкладки) два документа
обслуживаются процессами 8 и 9. У обоих свой адрес и свой счётчик.
После щелчка в первой вкладке и открытия второй возвращаемся в первую.
Затем переключаемся обратно и нажимаем кнопку во второй.

| Первая после возврата | Вторая до щелчка | Вторая после щелчка |
| --- | --- | --- |
| ![Первая, 42](media/orbita-dec26-v8-first-retained.webp) | ![Вторая, 41](media/orbita-dec26-v8-second-retained.webp) | ![Вторая, 42](media/orbita-dec26-v8-second-clicked.webp) |

<a id="dec26-orbimg"></a>

### Импорт программ в Orbita и запуск из ORBIMG

Оба кадра получены в настольной Orbita, 1920 × 1080, масштаб 100 %,
QEMU TCG q35, программный вывод через GOP, тестовая сборка с SSE2.
В [первом тесте](compat.md#импорт-в-orbimg) с двумя vCPU файлы на диске
Orbita после импорта Linux и Windows побайтово совпали с образами,
созданными `orbita-build`. Прямые запуски вернули коды 23, 27 и 23.

![Импорт двух файлов и три запуска в терминале](media/orbita-dec26-import.webp)

Во [втором тесте](compat.md#codex-cli-из-выпуска-linux) с одним vCPU
и 3072 МиБ на диске с программами есть только пакеты `hello`, `sysinfo`
и файл `codex.orbimg`. Все три команды вернули 0. Вывод совпал с запуском
исходного выпуска Linux в Orbita. Для `features list` также проверены по
байтам все 255 строк в сравнении с той же версией под Linux.

![Список функций из установленного образа Codex CLI](media/orbita-dec26-codex-image.webp)

<a id="dec26-codex-features"></a>

### Чтение конфигурации Codex CLI 0.180.0

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP,
QEMU TCG q35, 1 vCPU и 3072 МиБ, тестовая сборка с SSE2.
В [сценарии](compat.md#codex-cli-из-выпуска-linux) с `--short-name --features-list`
все три запуска завершились с кодом 0. У команды `features list` было до
пяти потоков, обработано 1055 системных вызовов. Вывод совпал с запуском
этой версии под Linux в пустом профиле по всем 16 737 байтам (255 строк).
Проверка не требует входа. Установка расширений и работа с сервисом
не проверялись.

![Список функций Codex CLI в терминале](media/orbita-dec26-codex-features.webp)

<a id="dec26-codex-kernel"></a>

### Codex CLI 0.180.0 на ядре Orbita

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP,
QEMU TCG q35, 1 vCPU, 3072 МиБ, стандартное ядро `x86_64-unknown-uefi`.
[Диск проверки](compat.md#codex-cli-из-выпуска-linux) содержит пакеты
`hello` и `sysinfo` и исходный Linux-бинарник Codex, 317 412 152 байта.
Программа сама выполнила перемещения при запуске. Загрузка на стороне
Orbita прошла без пакета `elf`, сеть отключена.

| Команда | Системные вызовы | Максимум потоков | Байт stdout | Код выхода |
| --- | ---: | ---: | ---: | ---: |
| `--version` | 394 | 3 | 18 | 0 |
| `--help` | 513 | 3 | 5620 | 0 |

В этой сборке Codex предупредил о невозможности создать псевдонимы
в PATH. После подключения тома процесса повторная проверка в сборке
с SSE2 прошла без этого предупреждения. Для `/pkg/codex` обработан
421 вызов версии и 536 вызовов справки, без неизвестных номеров. Дополнительно проверены первые восемь строк справки, 175 байт
через конвейер. Сеанс с учётной записью не проводился.

| Версия | Начало справки |
| --- | --- |
| [![Версия Codex CLI](media/orbita-dec26-codex-kernel.webp)](media/orbita-dec26-codex-kernel.webp) | [![Справка Codex CLI](media/orbita-dec26-codex-help.webp)](media/orbita-dec26-codex-help.webp) |

<a id="dec26-direct-x64"></a>

### Linux и Windows x86-64 с прямыми вызовами ядра

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP,
QEMU TCG q35, 2 vCPU. В одной сессии ядро с `test-kit,v8-browser` загрузило
с диска поставки `hello` и `sysinfo`. Тестовые программы находятся в
домашнем каталоге на временном системном диске. Пакета загрузчика на
диске нет. [Сценарий проверки](compat.md#прямой-запуск-из-терминала)
сверил результаты с диском и журналом ядра.

| Программа | PID | Системные вызовы | Байт в файле | Код выхода |
| --- | ---: | ---: | ---: | ---: |
| `./hello.elf` | 5 | 3 | 17 | 23 |
| `./hello.exe` | 6 | 3 | 20 | 27 |
| `./hello.elf 42` | 7 | 4 | 19 | 23 |

![Вывод трёх программ в терминале Orbita](media/orbita-dec26-console-kernel.webp)

<a id="dec26-69-tg-direct"></a>

### Telegram Desktop 7.5.4 через команду `bg telegram`

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP, QEMU TCG, 1 vCPU и 3072 МиБ. [Подготовленный диск](elf-runtime.md#быстрый-запуск-telegram-с-подготовленного-носителя) содержит официальный клиент Linux x86-64 с зависимостями. Гость открыл клиент без установки загрузчика. Сервер Wayland согласовал собственную рамку клиента. От команды до создания окна прошло 21,204 с, до первого кадра 58,365 с. Загрузка самой ОС в эти значения не входит.

После наведения на док проверены переход с приветствия к форме входа, открытие настроек, возврат к форме и закрытие окна внешней кнопкой. Процесс вернул 0. На втором снимке виден исходный терминал. В этом профиле сеть выключена, вход в аккаунт и обмен сообщениями не выполнялись.

| Миниатюра в доке | После закрытия |
| --- | --- |
| [![Приветствие и миниатюра Telegram](media/orbita-dec26-69-telegram-direct.webp)](media/orbita-dec26-69-telegram-direct.webp) | [![Терминал с командой запуска](media/orbita-dec26-69-telegram-closed.webp)](media/orbita-dec26-69-telegram-closed.webp) |

<a id="dec26-69-linux-direct"></a>

### Прямой запуск Linux x86-64 в терминале

Настольная Orbita, 1920 × 1080, QEMU TCG, 2 vCPU, программный вывод через GOP, масштаб 100 %. Оболочка запускает `./hello.elf` через обработчик ABI Orbita в пользовательском режиме. Программа вызывает `exit(23)` после записи. Сценарий `scripts/qemu-compat.py --native-linux` сверил 17 байт в файле `direct` с `Hello from Linux` и одним переводом строки. Код выхода проверяется отдельно по журналу. [Как повторить](elf-runtime.md#в-терминале).

![Вывод Linux-программы после перенаправления в файл](media/orbita-dec26-69-linux-direct.webp)

<a id="dec26-69-v8-article"></a>

### Обычный маршрут V8 с Vue 3.5.13

Настольная Orbita, 1920 × 1080, QEMU TCG, 2 vCPU, 3072 МиБ. Сервер вернул страницу `/article` с пустым контейнером и внешними скриптами. В журнале один процесс V8 15.8 и принятый ответ. Компонент отрисовал 41, после клика поменял число на 42, ширину индикатора и цвет кнопки. Обе фазы подтверждены отдельными HTTP-запросами. Время от запроса страницы до первого подтверждения составило 9 169 мс, от клика до второго подтверждения 500 мс. Это локальный сценарий с классическими скриптами. [Как повторить](browser-v8.md#как-отличить-v8-от-резервного-движка).

![Счётчик Vue в обычной вкладке с V8 после нажатия](media/orbita-dec26-69-v8-article.webp)

<a id="dec26-69-apk-journal"></a>

### Холодный запуск APK и сохранённая запись UTF‑8

Виртуальный телефон Orbita 69windows, QEMU x86‑64, 2 vCPU, 768 МиБ, 480×1040, GOP. Два раздельных гостевых прогона используют подписанные тестовые APK из репозитория. В каждом случае приложение один раз скачано по HTTP с локального стенда. Повторный запуск проходит с того же диска без сетевой карты.

В `scripts/qemu-apk-devices.py --application` объект `JournalApplication` увеличивает счётчик в `SharedPreferences`. На первом и втором экранах остаётся 1, даже после возврата. После холодной перезагрузки счётчик равен 2. Сценарий сравнивает все 125 байт личного журнала до и после каждой навигации.

| Первый запуск | Вторая Activity того же запуска |
| --- | --- |
| [![Первый запуск](media/orbita-dec26-69-apk-journal-start.webp)](media/orbita-dec26-69-apk-journal-start.webp) | [![Вторая Activity того же запуска](media/orbita-dec26-69-apk-journal-next.webp)](media/orbita-dec26-69-apk-journal-next.webp) |

В отдельном сценарии `--bytes` DEX записал строку «Привет, Orbita!» двумя фрагментами в `note.txt`. Проверка сверила все 92 байта записи OrbitaFS до и после перезапуска, в том числе имя пакета, SHA‑256 исходного APK, имя файла и само содержимое UTF‑8.

| Повторный запуск без сети | Записанный текст после перезагрузки |
| --- | --- |
| [![Повторный запуск без сети](media/orbita-dec26-69-apk-journal-relaunch.webp)](media/orbita-dec26-69-apk-journal-relaunch.webp) | [![Записанный текст после перезагрузки](media/orbita-dec26-69-apk-bytes-restored.webp)](media/orbita-dec26-69-apk-bytes-restored.webp) |

<a id="dec26-win32"></a>

### Windows x86 и x64 в Orbita

| Консольные программы Linux x64, Windows x64 и Windows x86 | Диалог Windows x86 | После нажатия «ОК» |
| --- | --- | --- |
| [![Вывод трёх программ](media/orbita-dec26-69-win-both-console.webp)](media/orbita-dec26-69-win-both-console.webp) | [![Вопрос из программы](media/orbita-dec26-69-win32-dialog.webp)](media/orbita-dec26-69-win32-dialog.webp) | [![Результат из window32.exe](media/orbita-dec26-69-win32-result.webp)](media/orbita-dec26-69-win32-result.webp) |

26 декабря 2026 года, загрузка 69windows, QEMU TCG, 2 vCPU, GOP 1920 × 1080. Сценарий [проверки](compat.md#воспроизводимая-проверка) сравнил данные, которые две консольные программы Windows записали в файлы. Оконное приложение `window32.exe` открывалось дважды. Два разных ответа вернули `6 x 7 = 42` и `Cancelled`. Каждый результат вставлен в терминал через буфер обмена и проверен на диске. Кадры сохранены без потерь. Эти маленькие исполняемые файлы из исходников проекта проверяют профиль `compat`.

<a id="dec26-apk-return"></a>

### Из APK в браузер и обратно по подтверждённой ссылке

Телефон в QEMU x86‑64, 69engine, кадры 480×1040. [Проверка](apk-browser-return.md) использует собственный подписанный Returning и локальную тестовую HTTPS-страницу. По кнопке Continue приложение запросило открытие сайта. В приватной вкладке ссылка с неверным `state` оставила браузер открытым. Правильная вызвала отдельный диалог передачи ответа тому же приложению.

| Страница в приватной вкладке | Системное подтверждение |
| --- | --- |
| [![Страница в приватной вкладке](media/orbita-dec26-69-apk-private-page.webp)](media/orbita-dec26-69-apk-private-page.webp) | [![Системное подтверждение](media/orbita-dec26-69-apk-private-reply.webp)](media/orbita-dec26-69-apk-private-reply.webp) |

Вторая Activity получила `Ready` из URI. По кнопке Back система вернула исходную Activity. По данным стенда был один запрос файла APK и один запрос сайта по TLS 1.3 и HTTP/1.1. История браузера не изменилась, установленный пакет совпал с исходным побайтно. `APK_BROWSER_RETURN_TLS13_PASS`. Вход в сторонний аккаунт не выполнялся.

| Данные получены через Intent | Возврат к первому экрану |
| --- | --- |
| [![Данные получены через Intent](media/orbita-dec26-69-apk-private-ready.webp)](media/orbita-dec26-69-apk-private-ready.webp) | [![Возврат к первому экрану](media/orbita-dec26-69-apk-private-back.webp)](media/orbita-dec26-69-apk-private-back.webp) |

<a id="dec26-telegram-qt"></a>

### Telegram Desktop 7.5.4 со своей строкой заголовка

| Наведение на значок дока | Настройки клиента |
| --- | --- |
| [![Telegram со своей строкой и реальной миниатюрой](media/orbita-dec26-69-telegram-qt-dock.webp)](media/orbita-dec26-69-telegram-qt-dock.webp) | [![Настройки, открытые в Telegram по нажатию](media/orbita-dec26-69-telegram-qt-settings.webp)](media/orbita-dec26-69-telegram-qt-settings.webp) |

26 декабря 2026 года. Telegram Desktop для Linux с сайта разработчика в
[изолированной доставке](elf-runtime.md#telegram-desktop-для-linux).
Orbita 69frame, QEMU TCG, 1 vCPU, 3 ГиБ памяти, GOP 1920 × 1080.
Снимки полного экрана сохранены без изменения пикселей в WebP. Qt рисует
три кнопки. Системный док показывает логотип из пакета и уменьшенный кадр
окна. В чистом профиле нажатия `Start Messaging` и `Settings` открыли
сначала способ входа, затем экран настроек. Нажатие на крестик внутри
панели вернуло к способу входа. Первый кадр клиента без прозрачных полей
занимает 720 × 500 пикселей. Сеть отключена, вход в аккаунт и отправка
сообщений не проверялись.

<a id="dec26-apk-restart"></a>

### Личные файлы APK после перезагрузки

В QEMU x86‑64 телефон 69frame с экраном 480×1040 установил тестовый Pocket с локального HTTP-стенда. Скрипт `scripts/qemu-apk-devices.py --pocket` проверил единственный `GET /pocket.apk`. После первого нажатия приложение записало значение 1 в `settings/counter.bin`. При повторном запуске без сетевой карты оно прочло 1, а второе нажатие сохранило 2. Проверка сверила все 95 байт записи OrbitaFS после каждой операции, включая SHA‑256 APK, имя пакета, каталог и байт файла. Маркер `APK_PRIVATE_FILES_REBOOT_PASS`.

| Повторный запуск без сети | Ещё одно нажатие |
| --- | --- |
| [![Повторный запуск без сети](media/orbita-dec26-69-apk-private-restored.webp)](media/orbita-dec26-69-apk-private-restored.webp) | [![Ещё одно нажатие](media/orbita-dec26-69-apk-private-next.webp)](media/orbita-dec26-69-apk-private-next.webp) |

<a id="dec26-route-device"></a>

### Android видит состояние сети Orbita

На сборке 69frame x86-64 в QEMU телефон 480×1040 получил подписанный
[Route.apk](../crates/orbita-apk/tests/route/RouteActivity.java) с
локального HTTP-сервера и установил его после подтверждения. После
обновления состояния на экране виден Ethernet. Второй запуск на том же диске
прошёл без сетевого устройства, в результате повторного нажатия **Refresh**
приложение по-прежнему показывает **Offline**. Проверены сохранность APK
и один запрос на сервер. `scripts/qemu-apk-devices.py --route` завершился
`APK_NETWORK_OFFLINE_REBOOT_PASS`. Запуск физического модема и внешнее
VPN-соединение этим тестом не проверяются.

| Виртуальный Ethernet | После перезагрузки без NIC |
| --- | --- |
| [![Виртуальный Ethernet](media/orbita-dec26-69-apk-ethernet.webp)](media/orbita-dec26-69-apk-ethernet.webp) | [![После перезагрузки без NIC](media/orbita-dec26-69-apk-offline.webp)](media/orbita-dec26-69-apk-offline.webp) |

<a id="dec26-terminal-download"></a>

### Закачка из терминала на ПК и телефоне

В QEMU x86-64 на сборке 69icon прогнали `scripts/qemu-terminal-guide.py --download`
и тот же сценарий с `--phone`. ПК использовал GOP 1920×1080. У телефона
`scanout=virtio-2d` 480×1040, масштаб 100%, метрики с меткой `backend=gop`.
Локальный HTTP-сервер приостановил ответ после 32 768 из 65 536 байт.
На обоих кадрах в терминале и уведомлении видны 50%. В этот момент файла
в «Загрузках» ещё не было. После возобновления сверили все байты на диске
и один запрос `GET /test`. Оба прогона завершились `TERMINAL_DOWNLOAD_PASS`.
Показанная скорость зависит от намеренной задержки ответа тестового сервера.

| Терминал ПК и уведомление | Панель над быстрыми клавишами |
| --- | --- |
| [![Терминал ПК и уведомление](media/orbita-dec26-69-terminal-progress.webp)](media/orbita-dec26-69-terminal-progress.webp) | [![Панель над быстрыми клавишами](media/orbita-dec26-69-terminal-mobile-progress.webp)](media/orbita-dec26-69-terminal-mobile-progress.webp) |

<a id="dec26-telegram-android"></a>

### Сведения о Telegram X на телефоне

[69icon](telegram-android.md) на виртуальном телефоне x86-64. Вывод VirtIO 2D 480×1040 с масштабом 100%, метка таймера `backend=gop`. В «Приложениях» выбран точный APK Telegram X 0.29.1.1817. Подлинный PNG извлечён из выбранного манифестом ресурса. Подпись проверена на хосте. Экран гостя показывает ограничения установки. Ни запуска мессенджера, ни входа в аккаунт не было.

| Файл в Загрузках | Просмотр APK и его значка |
| --- | --- |
| [![Файл в Загрузках](media/orbita-dec26-69-telegram-x-file.webp)](media/orbita-dec26-69-telegram-x-file.webp) | [![Просмотр APK и его значка](media/orbita-dec26-69-telegram-x-preview.webp)](media/orbita-dec26-69-telegram-x-preview.webp) |

<a id="dec26-telegram-settings"></a>

### Telegram Desktop и параметры клиента

| Переход к форме входа | Параметры официального клиента |
|:---:|:---:|
| [![Telegram после нажатия Start Messaging](media/orbita-dec26-69-telegram-login.webp)](media/orbita-dec26-69-telegram-login.webp) | [![Панель Settings в Telegram Desktop 7.5.4](media/orbita-dec26-69-telegram-settings.webp)](media/orbita-dec26-69-telegram-settings.webp) |

26 декабря 2026 года. Официальная Linux-версия Telegram 7.5.4 на рабочем столе Orbita, два последовательных нажатия в одноразовой ВМ без сетевого адаптера. Отображены полные кадры GOP после перехода в форму и открытия настроек. Окно закрылось через системный крестик, процесс завершился с кодом 0. Вход в аккаунт не выполнялся. Подробности в [документации запуска](elf-runtime.md).

<a id="dec26-terminal-checks"></a>

### Терминал на телефоне и ПК

Проверено на гостях x86-64 с `scripts/qemu-terminal-guide.py` и `--phone` на телефоне. На телефоне открыта «Справка», на ПК нажата F1. В обоих случаях Alt+→ показывает вторую страницу, Alt+← возвращает первую. Поиск `help fetch` оставляет четыре подходящие команды в новой таблице. Проверена команда `ps`, затем `sh run.sh > manual` со скриптом `help` и выгрузкой 16 разделов (5027 байт в этом образе). Конвейер `echo a,b | table -s , > result` дал точные четыре байта `a  b`. Оба прогона завершились `TERMINAL_GUIDE_PASS`.

| Панель быстрых действий | Первая страница справки |
| --- | --- |
| [![Панель быстрых действий](media/orbita-dec26-69-terminal-touch.webp)](media/orbita-dec26-69-terminal-touch.webp) | [![Первая страница справки](media/orbita-dec26-69-terminal-guide.webp)](media/orbita-dec26-69-terminal-guide.webp) |

| Поиск по командам | Справка на рабочем столе |
| --- | --- |
| [![Поиск по командам](media/orbita-dec26-69-terminal-search.webp)](media/orbita-dec26-69-terminal-search.webp) | [![Справка на рабочем столе](media/orbita-dec26-69-terminal-desktop.webp)](media/orbita-dec26-69-terminal-desktop.webp) |

Телефон работает в режиме VirtIO 2D, 480×1040, масштаб 100%. На рабочем столе использован UEFI GOP, 1920×1080. Кадры сохранены из QEMU без изменения пикселей.

<a id="dec26-telegram-linux"></a>

### Telegram Desktop 7.5.4 в окне Orbita

[![Официальный клиент Linux в гостевом окне Orbita с кнопкой Start Messaging](media/guest-telegram-orbita-welcome-2026-12-26.webp)](media/guest-telegram-orbita-welcome-2026-12-26.webp)

[![После клика по Start Messaging появилось приглашение войти с телефона](media/guest-telegram-orbita-form-2026-12-26.webp)](media/guest-telegram-orbita-form-2026-12-26.webp)

Один клик открывает «Scan From Mobile Telegram». Гость без сети. Вместо QR клиент ожидает подключения. Проверка остановлена перед вводом данных, в кадре видны обе панели управления окном.
Оба кадра из гостя x86-64 UEFI, QEMU TCG, 1920×1080, штатный масштаб.
Пакет передаёт поверхности Wayland через SDK. Снимки сделаны с UEFI GOP,
сохранены в WebP без потерь. После нажатия изменилось 31,2 % контрольной
области. Подробности есть в [журнале этапа](stages/stage-i-packages.md).

<a id="dec26-linux-notify"></a>

### Уведомление Linux от GDBus

[![Настоящая системная карточка Linux · GDBus и подтверждение доставки в окне приложения](media/guest-linux-gdbus-channel-2026-12-26.webp)](media/guest-linux-gdbus-channel-2026-12-26.webp)

Нажатие «Отправить» вызвало `Notify` из Linux-программы `gdbus`. В окне виден возвращённый номер 1, справа сверху — карточка Orbita. Гость работал без сети.
QEMU TCG, UEFI x86-64, 1920×1080, UEFI GOP, два виртуальных процессора, 1 ГиБ ОЗУ, стандартный масштаб. Сохранён полный кадр без потерь.

<a id="dec26-browser-float"></a>

## Страница под кнопками браузера

| Ссылка под адресом | После прокрутки до конца |
| --- | --- |
| ![Бирюзовая полоса видна между кнопками и по краям](media/orbita-dec26-69-toolbar-float.webp) | ![Последняя ссылка выше адреса](media/orbita-dec26-69-toolbar-end.webp) |

В госте QEMU TCG x86-64, UEFI, профиль телефона, программный рендеринг
480×1040 при штатном масштабе. Кадры сняты из буфера экрана и сохранены
в WebP без потерь. В тесте `qemu-web.py --phone --toolbar` локальная
страница содержит две соседние полосы разного цвета и ссылку под панелью.
Нажатие на адрес открывает редактор, а после прокрутки последняя ссылка
доступна. Сервер получил только `/coast` и `/arrival`.

| Ввод с выделением прежнего адреса | Переход без удаления по символам |
| --- | --- |
| ![Адрес и экранная клавиатура](media/orbita-dec26-69-toolbar-edit.webp) | ![Вторая страница открыта](media/orbita-dec26-69-toolbar-replaced.webp) |

В этой же проверке адрес ведёт на локальный узел QEMU. Новая строка
заменяет выделение за один ввод, кнопки пропускают фон новой страницы.

<a id="dec26-arm-terminal"></a>

### Быстрые команды терминала на ARM64

![Терминал в госте ARM64](media/orbita-dec26-69-terminal-arm64.webp)

Гость QEMU virt ARM64, VirtIO GPU, программный рендеринг при штатном масштабе
480×1040. Кадр без потерь из прогона `qemu-arm-audio.py --disconnected`.
После запуска из терминала проверены воспроизведение FLAC, фоновый режим,
пауза, продолжение и состояние после запуска без аудиоустройства.

<a id="dec26-phone-recents"></a>

### 26 декабря · Недавние приложения на телефоне

QEMU, Orbita Phone test-kit, virtio-2d 480 × 1040, масштаб 100 %.
[Повторить сценарий](phone-recents.md#воспроизведение).
Проверка сравнивает уменьшенные кадры с тремя открытыми окнами.
После смахивания калькулятора два свайпа между оставшимися карточками
возвращают к браузеру. Касание восстанавливает его в полный экран.
Кадры записаны до коррекции оттенка стеклянных кнопок на миниатюрах.

| Последнее окно | Горизонтальный свайп |
| --- | --- |
| [![Последнее окно](media/orbita-dec26-69-recents-about.webp)](media/orbita-dec26-69-recents-about.webp) | [![Горизонтальный свайп](media/orbita-dec26-69-recents-pan.webp)](media/orbita-dec26-69-recents-pan.webp) |

| Калькулятор в центре | Смахивание вверх |
| --- | --- |
| [![Калькулятор в центре](media/orbita-dec26-69-recents-calculator.webp)](media/orbita-dec26-69-recents-calculator.webp) | [![Смахивание вверх](media/orbita-dec26-69-recents-toss.webp)](media/orbita-dec26-69-recents-toss.webp) |

| Остались два окна | Возврат в браузер |
| --- | --- |
| [![Остались два окна](media/orbita-dec26-69-recents-browser.webp)](media/orbita-dec26-69-recents-browser.webp) | [![Возврат в браузер](media/orbita-dec26-69-recents-resumed.webp)](media/orbita-dec26-69-recents-resumed.webp) |

<a id="dec26-gdbus"></a>

### Уведомление Linux-приложения в Orbita

ПК, QEMU, 1920 × 1080, масштаб 100 %, программный рендер, UEFI GOP.

После нажатия «Отправить» клиент `/usr/bin/gdbus` из Debian отправил сообщение через гостевую службу D-Bus и получил `(uint32 1,)`. В правом верхнем углу виден системный баннер, в окне — подтверждение. Гость загружен без сетевого устройства.

[![GDBus перед отправкой уведомления](media/guest-linux-gdbus-ready-2026-12-26.webp)](media/guest-linux-gdbus-ready-2026-12-26.webp)
[![Настоящее уведомление GDBus на рабочем столе](media/guest-linux-gdbus-sent-2026-12-26.webp)](media/guest-linux-gdbus-sent-2026-12-26.webp)

<a id="dec26-wireguard-rules"></a>

### Маршруты в настройках WireGuard

Гостевой ПК, QEMU, 1280 × 800, программный рендер, вывод UEFI GOP,
масштаб 100 %. Два прямых исключения и одно правило VPN сохранены.
[Как настроить маршруты](vpn.md#правила-трафика)

[![Список из трёх правил](media/orbita-dec26-69-vpn-saved.webp)](media/orbita-dec26-69-vpn-saved.webp)

Гостевой телефон, QEMU, 480 × 1040, программный рендер, UEFI GOP,
масштаб 100 %. После добавления записи клавиатура скрыта, доступны все три переключателя.

[![Три правила в Orbita Phone](media/orbita-dec26-69-vpn-rules-phone.webp)](media/orbita-dec26-69-vpn-rules-phone.webp)

<a id="dec26-apk-tint"></a>

### Android Toast с двумя цветами

[Tint](apk-spans.md) в госте 69dock x86-64, QEMU, virtio-2d 480×1040 при
масштабе 100 %. Подпись «Только в приложении» рисует оболочка.

| Кнопка приложения | Подпись оболочки и два цвета |
| --- | --- |
| [![Кнопка приложения](media/orbita-dec26-69-tint-app.webp)](media/orbita-dec26-69-tint-app.webp) | [![Подпись оболочки и два цвета](media/orbita-dec26-69-tint-toast.webp)](media/orbita-dec26-69-tint-toast.webp) |

<a id="dec26-glass-dock"></a>

### Док и браузер после открытия с панели

Виртуальный ПК, 1280 × 800, масштаб 100 %, QEMU x86‑64, программный
рендер с выводом UEFI GOP. На первом кадре курсор над браузером.
На втором запущено приложение с прямым стыком панели и страницы.

| Наведение | Новая вкладка |
|---|---|
| [![Подъём значка под курсором](media/orbita-dec26-69-glass-dock.webp)](media/orbita-dec26-69-glass-dock.webp) | [![Панель и начало страницы](media/orbita-dec26-69-browser-top.webp)](media/orbita-dec26-69-browser-top.webp) |

<a id="dec26-storage-inspector"></a>

### Хранилища страницы в мобильных DevTools

Виртуальный телефон, 480 × 1040, масштаб 100 %, программный рендер.
В [проверке](../scripts/qemu-web.py) страница создала тестовые записи.
После тапа инспектор показывает значение выбранного ключа. Переключение
на соседнее хранилище не перезагружает страницу.

| localStorage | sessionStorage |
|---|---|
| [![Значение station](media/orbita-dec26-69-devtools-storage-value.webp)](media/orbita-dec26-69-devtools-storage-value.webp) | [![Значение report.section](media/orbita-dec26-69-devtools-storage-session-value.webp)](media/orbita-dec26-69-devtools-storage-session-value.webp) |

<a id="dec26-telegram-wayland"></a>

### Первый кадр официального Telegram Desktop

[![Приветственное окно Telegram Desktop для Linux, 978×618](media/guest-telegram-desktop-2026-12-26.webp)](media/guest-telegram-desktop-2026-12-26.webp)

Оригинальный клиент 7.5.4 запущен в ring 3 Orbita на двух виртуальных
процессорах x86‑64. Сервер Wayland принял поверхность клиента через
`wl_shm`. Это первый видимый кадр программы, снятый без сетевого адаптера
и аккаунта. [Проверка и ограничения](elf-runtime.md#первый-кадр-telegram-desktop).

<a id="dec26-apk-envelope"></a>

### Передача заметки в другую Activity

[Envelope](apk-bundle.md) в Orbita Phone x86-64, сборка 69envelope.
QEMU, 480 × 1040, программный рендер, вывод virtio-2d, масштаб 100 %.
После Preview открыт исходный текст из Bundle. Проверен и обратный
переход по кнопке Edit.

| Редактор заметки | Исходная строка и её длина |
| --- | --- |
| [![Редактор заметки](media/orbita-dec26-69-envelope-note.webp)](media/orbita-dec26-69-envelope-note.webp) | [![Исходная строка и её длина](media/orbita-dec26-69-envelope-preview.webp)](media/orbita-dec26-69-envelope-preview.webp) |

<a id="dec26-apk-fetch"></a>

### Установка второго APK через DownloadManager и GitHub

Проверка на [Orbita Phone в QEMU](apk-download-manager.md), сборка 69net18,
x86-64, экран 480 × 1040, virtio-2d, масштаб 1. Для двух доменов GitHub в
образ включена тестовая настройка прокси. Сначала запрос отменили, затем
разрешили заново.

| Запрос из Fetch | Подтверждение адреса github.com |
| --- | --- |
| [![Запрос из Fetch](media/orbita-dec26-69-fetch-main.webp)](media/orbita-dec26-69-fetch-main.webp) | [![Подтверждение адреса github.com](media/orbita-dec26-69-fetch-confirm.webp)](media/orbita-dec26-69-fetch-confirm.webp) |

| Скачано 120 512 байт, подпись ещё не проверена | После явного сохранения |
| --- | --- |
| [![Скачано 120 512 байт, подпись ещё не проверена](media/orbita-dec26-69-fetch-queue-ready.webp)](media/orbita-dec26-69-fetch-queue-ready.webp) | [![После явного сохранения](media/orbita-dec26-69-fetch-saved.webp)](media/orbita-dec26-69-fetch-saved.webp) |

| Установщик подтвердил подпись v2 | После перезапуска видны две установки |
| --- | --- |
| [![Установщик подтвердил подпись v2](media/orbita-dec26-69-fetch-review.webp)](media/orbita-dec26-69-fetch-review.webp) | [![После перезапуска видны две установки](media/orbita-dec26-69-fetch-catalog.webp)](media/orbita-dec26-69-fetch-catalog.webp) |

| Ярлыки обоих приложений без сети | Удержание вызвало сообщение приложения |
| --- | --- |
| [![Ярлыки обоих приложений без сети](media/orbita-dec26-69-fetch-home.webp)](media/orbita-dec26-69-fetch-home.webp) | [![Удержание вызвало сообщение приложения](media/orbita-dec26-69-fetch-long.webp)](media/orbita-dec26-69-fetch-long.webp) |

Файлы на отдельном диске гостя совпали с проверенными по размеру,
SHA-256 и подписи образцами. [Hello World Self-Aware](apk-release.md)
читает `Build.SERIAL` как `unknown`. Долгое нажатие меняет только буфер
этого приложения. Обычный системный буфер на этом шаге недоступен.
Сторонние APK и сертификат тестовой сети в эти материалы не включены.

<a id="dec26-glass-browser"></a>

### Стекло браузера и скачивание с PyPI

| Тёмная тема | Светлая тема |
| --- | --- |
| [![Тёмное стекло](media/orbita-dec26-69-glass-dark.webp)](media/orbita-dec26-69-glass-dark.webp) | [![Светлое стекло](media/orbita-dec26-69-glass-light.webp)](media/orbita-dec26-69-glass-light.webp) |

Нативный браузер из `open browser`, QEMU TCG, EFI 69glassB без сетевых
тестовых сертификатов, 1280×800, UEFI GOP, масштаб 1×. Обычное окно на
рабочем столе. Для второго кадра выполнена команда `theme light`.

| Передача | Сохранение через кнопку возле адреса | Результат |
| --- | --- | --- |
| [![Дуга у адреса](media/orbita-dec26-69-glass-progress.webp)](media/orbita-dec26-69-glass-progress.webp) | [![Выбор сохранения](media/orbita-dec26-69-glass-menu.webp)](media/orbita-dec26-69-glass-menu.webp) | [![Результат](media/orbita-dec26-69-glass-saved.webp)](media/orbita-dec26-69-glass-saved.webp) |

`scripts/qemu-web-online.py --archive`, QEMU TCG, изолированный EFI 69net17,
1920×1080, GOP, 1×. В этом диагностическом образе используется разрешённый
прокси среды. Открыт реальный [релиз Requests](https://pypi.org/project/requests/2.34.2/).
От запроса до завершения передачи архива прошло 483,144 мс. В госте
сохранено 142 856 байт, SHA-256 совпал с опубликованным. После закрытия
уведомления изменилось 145 пикселей в проверяемой части документа.
Прогон зафиксировал шесть одновременных запросов. Из 24 запросов
14 завершились успешно. Прокси отказал в доступе к аналитике, рекламе,
пожертвованиям и семи изображениям с другого домена. Сценарии страницы
опубликовали результат через 65,4 с при одновременной сборке.
Это не время передачи одного архива.

| Прямое скачивание на ПК | На телефоне |
| --- | --- |
| [![Результат на ПК](media/orbita-dec26-69-web-desktop-flat.webp)](media/orbita-dec26-69-web-desktop-flat.webp) | [![Результат на телефоне](media/orbita-dec26-69-web-mobile-flat.webp)](media/orbita-dec26-69-web-mobile-flat.webp) |

В том же тестовом профиле с `--download` и с `--phone --download` получен
один файл `pip-25.3-py3-none-any.whl`. ПК выводит 1920×1080 напрямую через GOP,
телефон использует программную отрисовку в 480×1040 и вывод virtio-2d.
В обоих гостях масштаб 1×. На дисках одинаковые 1 778 622 байта, SHA-256 начинается с `96559433`.
Пакет сохранён без установки. На ПК передача заняла 988,565 мс,
на телефоне 1313,135 мс. Время работы накопителя и ввода в эти значения
не входит. На более поздней сборке повышен контраст имени файла в меню.

<a id="dec26-apk-devices"></a>

### Обновление темы и показания батареи в приложениях Android

| Тёмная тема | После выбора светлой темы |
| --- | --- |
| [![Тёмная тема](media/orbita-dec26-69-viewport-dark.webp)](media/orbita-dec26-69-viewport-dark.webp) | [![После выбора светлой темы](media/orbita-dec26-69-viewport-light.webp)](media/orbita-dec26-69-viewport-light.webp) |

На телефоне 69vpn в QEMU смена темы из центра управления вызвала
`onConfigurationChanged` в приложении [Viewport](apk-viewport.md).
Обновление строки произошло без нажатия на кнопку APK.

| Новый заряд наверху, прежнее значение в APK | Повторный запрос показал зарядку |
| --- | --- |
| [![Новый заряд наверху, прежнее значение в APK](media/orbita-dec26-69-battery-snapshot.webp)](media/orbita-dec26-69-battery-snapshot.webp) | [![Повторный запрос показал зарядку](media/orbita-dec26-69-battery-charging.webp)](media/orbita-dec26-69-battery-charging.webp) |

| Заряд 0 % | Батарея отсутствует |
| --- | --- |
| [![Заряд 0 %](media/orbita-dec26-69-battery-zero.webp)](media/orbita-dec26-69-battery-zero.webp) | [![Батарея отсутствует](media/orbita-dec26-69-battery-absent.webp)](media/orbita-dec26-69-battery-absent.webp) |

Источник показаний в тесте [Charge](apk-battery.md) — эмулятор модема.
При отключении батареи значок исчез с экрана. Все кадры сохранены с
виртуального телефона 480 × 1040 без сжатия с потерями.

<a id="dec26-usb-volume"></a>

### 26 декабря · Кнопка громкости на USB HID

[![Изменение общей громкости на 67 процентов](media/orbita-dec26-69-usb-volume.webp)](media/orbita-dec26-69-usb-volume.webp)

Сборка `69volume`, QEMU TCG x86-64, GOP 1280 × 800. Виртуальный
USB-пульт снял заглушение звука и поднял общий уровень с 62 до 67%.
В профиле сохранены 67% для выхода и 100% для шести приложений.
Направление вывода в QEMU — AC97 с отключённым звуком хоста.
[Условия проверки](usb-hid.md).

<a id="dec26-devtools-network"></a>

### Браузер и вкладка «Сеть»

[![Язык страницы, этапы загрузки и тайминги CSS](media/guest-browser-network-2026-12-26.webp)](media/guest-browser-network-2026-12-26.webp)

Локальная страница показывает `navigator.userAgent` и список языков
из JavaScript. Внизу видна вкладка «Сеть» после F12 с измерениями
первой загрузки и реального запроса CSS. В QEMU TCG с Intel 82576 сервер
также получил `/language/ru`. [Как повторить](drivers/ethernet.md).

<a id="dec26-ble-settings"></a>

### 26 декабря · Два независимых подключения в разделе «Сеть»

[![Настройки сети, Bluetooth USB и Bluetooth LE в ВМ](media/orbita-dec26-69-ble-settings.webp)](media/orbita-dec26-69-ble-settings.webp)

`69hci`, QEMU x86-64 TCG, GOP 1280 × 800, тестовый профиль. Адаптер
заявил LE в ответе на разрешённое чтение свойств USB. Отдельный контроллер
H4 обслуживает виртуальную мышь HID over GATT. Раздельное отключение
проверено [скриптом](bluetooth-hid.md). Физическая мышь не подключалась.

<a id="dec26-usb-keys"></a>

### 26 декабря · Клавиатура и смена устройства во время ввода

[![Ввод с 6KRO, NKRO и PS/2 в терминале](media/orbita-dec26-69-usb-keys.webp)](media/orbita-dec26-69-usb-keys.webp)

Сборка `69hci`, QEMU TCG, GOP 1280 × 800. Синтетический USB-приёмник
открыл терминал через 6KRO и отправил восемь одновременных нажатий
через NKRO. В последней команде «A» введена с Shift ещё на USB,
а «bc» набрано после его отключения на PS/2. Тест сверил содержимое
обоих файлов в госте. [Сценарий](usb-hid.md).

<a id="dec26-usb-hci"></a>

### 26 декабря · Чтение версии USB-адаптера Bluetooth

[![Устройства, карточка USB Bluetooth HCI 5.3](media/orbita-dec26-69-usb-hci.webp)](media/orbita-dec26-69-usb-hci.webp)

Сборка `69hci`, профиль `test-kit`. Кадр QEMU TCG x86-64 через GOP
1280 × 800 после нажатия кнопки в карточке. Контроллер 1209:0070
программный. Гость прочёл версию HCI 5.3, код производителя 0x0077,
номера 0x1234 и 0xabcd и объявленную поддержку LE. Реального
радиосоединения или сопряжения не было. После замены адаптер с той же
парой идентификаторов ждал нового согласия. [Сценарий](bluetooth-hid.md).

<a id="dec26-vpn-shell"></a>

## Управление WireGuard через терминал

[Сценарий](../scripts/qemu-vpn.py) `--shell` в QEMU с одноразовым локальным профилем. Вывод со списком, маршрутами, результатом `ping` и состоянием записан на гостевой диск. Защищённый сеанс устанавливается перед проверкой ICMP. После этого кадра сценарий выключил туннель и прочитал `vpn=off` из гостевой файловой системы. [Команды и повторение проверки](vpn.md#терминал-и-сценарии).

![Последовательность команд VPN в Orbita](media/orbita-dec26-69-vpn-terminal.webp)

<a id="dec26-vpn"></a>

### WireGuard на ПК и телефоне

| Отправлен запрос и получен ответ | После отключения |
| --- | --- |
| [![Счётчики трафика VPN на ПК](media/orbita-dec26-69-vpn-desktop-usage.webp)](media/orbita-dec26-69-vpn-desktop-usage.webp) | [![Отключённый профиль на ПК](media/orbita-dec26-69-vpn-desktop-off.webp)](media/orbita-dec26-69-vpn-desktop-off.webp) |
| [![Маршрут и трафик на телефоне](media/orbita-dec26-69-vpn-phone-usage.webp)](media/orbita-dec26-69-vpn-phone-usage.webp) | [![После отключения на телефоне](media/orbita-dec26-69-vpn-phone-off.webp)](media/orbita-dec26-69-vpn-phone-off.webp) |

Гостевые системы 69vpn x86-64 test-kit в QEMU TCG. Программный рендер, масштаб 100%. На ПК GOP 1280×800, на телефоне VirtIO 2D 480×1040. В обоих случаях реальный клиент выбрал профиль `Local lab.conf` и выполнил обмен с локальным BoringTun через виртуальный Ethernet. На диске гостя проверен ответ команды `ping 10.83.0.2`. До отключения счётчики показывают по 56 байт внутри туннеля. После отключения остаётся доступен предварительный просмотр профиля. Четыре WebP совпадают с исходными PPM по каждому пикселю. [Сценарий и ограничения](vpn.md).

<a id="dec26-ble-hid"></a>

### Перенос окна виртуальной мышью Bluetooth LE

[![Исходное положение терминала](media/orbita-dec26-69-ble-before.webp)](media/orbita-dec26-69-ble-before.webp)

[![Терминал после 16 уведомлений BLE-мыши](media/orbita-dec26-69-ble-drag.webp)](media/orbita-dec26-69-ble-drag.webp)

Сборка 69ble test-kit, QEMU TCG, GOP 1920×1080, масштаб 100%.
Слева граница окна сместилась с x=520 на x=680.
На втором кадре синтетическая мышь ещё удерживает заголовок.
Кадры WebP без потерь из гостя. [Условия и границы стенда](bluetooth-hid.md).

<a id="dec26-pypi-history"></a>

### Реальная страница PyPI на телефоне и возврат к описанию

| Файлы выпуска | После возврата |
|---|---|
| [![Файлы Requests](media/orbita-dec26-69-pypi-files.webp)](media/orbita-dec26-69-pypi-files.webp) | [![Описание Requests](media/orbita-dec26-69-pypi-description.webp)](media/orbita-dec26-69-pypi-description.webp) |

Гостевая Orbita Phone 69net13, QEMU TCG, VirtIO 480×1040, программный
рендер, масштаб 100%. Использована настоящая [страница проекта](https://pypi.org/project/requests/)
по HTTPS через изолированный тестовый прокси. В госте загружено 13 из 23
ресурсов. Прокси не разрешил 10 обращений к серверам картинок, аналитики,
пожертвований и рекламы. При навигации количество блоков разметки менялось
306 → 271 → 306 на телефоне и 507 → 324 → 507 на ПК (GOP 1920×1080).
Проверены нажатие экранной кнопки на телефоне и клавиши Alt+← на ПК.
При одновременных сборках в TCG первый результат сценариев появился
через 36,98 с на телефоне и 27,47 с на ПК. Измерения относятся к этой
проверке и не оценивают время на физическом устройстве.

<a id="dec26-igb"></a>

### Intel 82576 после переподключения кабеля

[![Терминал с eth-igb после загрузки страницы](media/guest-ethernet-igb-2026-12-26.webp)](media/guest-ethernet-igb-2026-12-26.webp)

Desktop EFI, QEMU 10.0.13, Q35, TCG, UEFI GOP 1920 × 1080, масштаб 100%.
После повторного получения адреса браузер прочитал 786 593 байта HTML
и запросил таблицу стилей с одноразовым именем. На кадре `ifconfig`
показывает 561 принятый и 616 отправленных кадров. Значение
`speed_mbps=1000` сообщает согласованный режим виртуальной линии.
[Условия и воспроизведение](drivers/igb.md).

<a id="dec26-usb-diagnostics"></a>

### Диагностика интерфейсов составного приёмника

[![Рабочая клавиатура с мышью и отказ Boot Protocol](media/orbita-dec26-69-usb-diagnostics.webp)](media/orbita-dec26-69-usb-diagnostics.webp)

[![Неподдерживаемый USB-Serial до замены на мышь](media/orbita-dec26-69-usb-unbound.webp)](media/orbita-dec26-69-usb-unbound.webp)

Сборка 69usbdiag test-kit, QEMU TCG, GOP 1280×800, масштаб 100%.
На первом кадре виртуальный приёмник `1209:0069` передаёт данные
через интерфейс 1, при этом интерфейс 0 отклонил Boot Protocol.
На втором кадре после снятия ветви в поиске найден отдельный адаптер
`0403:6001` с неподдерживаемым классом. Оба снимка сохранены из гостя
без потерь. [Воспроизведение](usb-hid.md#диагностика-интерфейсов).

<a id="dec26-usb-combo"></a>

### Клавиатура и мышь на одном канале USB

[![Отчёты Mouse и Keyboard#13 через один интерфейс](media/orbita-dec26-69-usb-combo.webp)](media/orbita-dec26-69-usb-combo.webp)

Сборка 69combo test-kit, QEMU TCG, GOP 1920×1080, масштаб рабочего
стола 100%, терминала 80%. На порту 6.3.2 интерфейс 1 синтетического
приёмника 1209:0069 передаёт отчёты мыши и клавиатуры через один
Interrupt IN. Клавиатура на порту 6.1 проверяет ввод после снятия
приёмника. [Воспроизведение](usb-hid.md#один-канал-для-мыши-и-клавиатуры).
Снимок сохранён из гостя в WebP без потерь.

<a id="dec26-panel-trial"></a>

### Подбор пропорций для сверхширокого экрана

[![Пробное переключение, вид при растяжении на панели 32∶9](media/orbita-dec26-69-panel-trial.webp)](media/orbita-dec26-69-panel-signal.webp)

Кадр рабочего стола **Orbita test-kit**, QEMU TCG, OVMF, программный вывод
через один GOP, масштаб 100%. Сигнал 1920×1080, рабочее пространство
2560×720. На миниатюре смоделировано растяжение на физической панели 32∶9
изменением соотношения сторон. По клику открывается **исходный** кадр
виртуального разъёма без такого пересчёта. В терминале запущена команда
`display 1 aspect 32:9`, идёт обратный отсчёт. После 15 секунд без
подтверждения в журнале и новом снимке проверен возврат на прямой GOP.
[Как проверить режим экрана](displays.md#panel-shape).

<a id="dec26-usb-cascade"></a>

### Составной приёмник через пять хабов USB

[![Терминал Orbita показывает мышь на порту 6.3.3.3.3.2](media/orbita-dec26-69-usb-cascade.webp)](media/orbita-dec26-69-usb-cascade.webp)

Сборка 69hub2 test-kit, QEMU TCG, OVMF, GOP 1920×1080, масштаб рабочего
стола 100%, терминала 90%. Команда `usb devices` показывает пять
полноскоростных хабов, соседнюю клавиатуру на порту 6.1 и тестовый
приёмник 1209:0069 на ветви 6.3.3.3.3.2. На момент снимка окно перемещено
на 160 пикселей. Восьмибайтный отчёт с ID 11 содержит служебное поле
и знаковые оси Y и X по 12 бит. Состояние кнопок передаётся с ID 12.

[Сценарий проверки](usb-hid.md#проверка-каскада-хабов) затем отключил
и вернул ветвь, проверил порядок снятия устройств и ввод с оставшейся
клавиатуры. Сохранён исходный кадр в WebP без потерь. Это эмуляция
на `nec-usb-xhci` за PCIe, без физической USB-периферии.

<a id="dec26-web-controls"></a>

### Скрипты и стили на реальных страницах

| Поиск на crates.io | Раздел файлов PyPI |
| --- | --- |
| [![Ввод serde в поле поиска](media/orbita-dec26-69-browser-online-query.webp)](media/orbita-dec26-69-browser-online-query.webp) | [![Первое нажатие на Release files](media/orbita-dec26-69-browser-online-files.webp)](media/orbita-dec26-69-browser-online-files.webp) |

Гостевая ОС, QEMU TCG без аппаратного ускорения, 26 декабря. Тестовая
сборка получила страницы с публичных HTTPS-доменов через разрешённый
сетевой шлюз стенда. На ПК ввод и очистка поиска прошли. На телефоне
открылся раздел файлов, обратный переход в том прогоне не удался.
[Измерения и ограничения](browser-performance.md#dec26-script-controls).

| Отдельные углы и маски на ПК | Та же вёрстка на мобильной ширине |
| --- | --- |
| [![Сохранённая страница на ПК](media/orbita-dec26-69-browser-layout-desktop.webp)](media/orbita-dec26-69-browser-layout-desktop.webp) | [![Сохранённая страница на телефоне](media/orbita-dec26-69-browser-layout-phone.webp)](media/orbita-dec26-69-browser-layout-phone.webp) |

Нижняя пара кадров получена на хосте движком Orbita после следующей
правки радиусов. Источник — сохранённые ресурсы сайта, размеры области
страницы 1100 × 700 и 390 × 810. Состояние ленты новостей в этом наборе
нельзя использовать для проверки доступа в интернет.

<a id="dec26-vmkit"></a>

### Тестовая сборка в Orbita VM

| Запуск Linux ELF и Windows PE | Повторная загрузка с того же диска |
| --- | --- |
| [![Терминал с двумя результатами](media/orbita-dec26-69-vm-terminal.webp)](media/orbita-dec26-69-vm-terminal.webp) | [![Повторная загрузка Orbita VM](media/orbita-dec26-69-vm-boot.webp)](media/orbita-dec26-69-vm-boot.webp) |

[Сценарий](../scripts/test-kit-vm.py) запустил обе программы из
`/home/user/Lab/Apps`. В терминале видно их фактическое содержимое вывода.
Проверены и байты файлов после повторного запуска. Установочные примеры
сохранились, новых файлов во второй раз создано 0. Эти два кадра сняты
в локальной сборке Orbita VM с программной эмуляцией x86-64 и llvmpipe.
Для [готовых архивов](test-kit-vm.md) нужны KVM или WHP.

<a id="dec26-testkit"></a>

### Инструкция и примеры на рабочем столе

| Демо из установщика | Инструкция |
| --- | --- |
| [![Первый вход с USB](media/orbita-dec26-69-lab-demo.webp)](media/orbita-dec26-69-lab-demo.webp) | [![Старт.md](media/orbita-dec26-69-md-guide.webp)](media/orbita-dec26-69-md-guide.webp) |
| Диалог Windows | Установка APK |
| [![Результат диалога](media/orbita-dec26-69-lab-result.webp)](media/orbita-dec26-69-lab-result.webp) | [![Сведения о счётчике](media/orbita-dec26-69-lab-install.webp)](media/orbita-dec26-69-lab-install.webp) |
| Счётчик при открытии | После нажатия |
| [![Начальное значение](media/orbita-dec26-69-lab-counter.webp)](media/orbita-dec26-69-lab-counter.webp) | [![Добавлено семь](media/orbita-dec26-69-lab-plus.webp)](media/orbita-dec26-69-lab-plus.webp) |

[Состав и запуск](test-kit.md). Кадры от 26 декабря в QEMU TCG x86-64
с OVMF. Для демо выбран режим GOP 1920 × 1080, для [проверки рабочего
стола](../scripts/qemu-test-kit.py) 1280 × 800. Примеры взяты из репозитория.
Пользователь подтверждает установку APK и запуск программы Windows.

### «Устройства» в тестовой версии

| Сведения о системе | Подключённая USB-мышь |
| --- | --- |
| [![Устройства и RAM 1 GiB](media/orbita-dec26-69-hardware-devices.webp)](media/orbita-dec26-69-hardware-devices.webp) | [![После подключения мыши](media/orbita-dec26-69-hardware-connected.webp)](media/orbita-dec26-69-hardware-connected.webp) |
| После отключения | Повторный поиск |
| [![Поиск больше не находит мышь](media/orbita-dec26-69-hardware-detached.webp)](media/orbita-dec26-69-hardware-detached.webp) | [![Поиск PCI](media/orbita-dec26-69-hardware-pci.webp)](media/orbita-dec26-69-hardware-pci.webp) |

26 декабря 2026 года. QEMU TCG x86-64, 4 CPU, 1024 МиБ, OVMF, UEFI GOP
1280 × 800, масштаб 1. [Проверка](../scripts/qemu-hardware.py) с
`--auto-refresh` подключила и отключила QEMU USB Mouse через xHCI.
Поиск обновился без F5. На раскрытой карточке видны источник и полный
отчёт драйвера.

<a id="dec26-usb-receiver"></a>

### Диагностика ввода до запуска ОС

| Движение обычной USB-мыши | Нажатие с составного приёмника |
| --- | --- |
| [![USB HID 0627:0001](media/orbita-dec26-69-setup-input-usb.webp)](media/orbita-dec26-69-setup-input-usb.webp) | [![USB HID 1209:0069, интерфейс 1](media/orbita-dec26-69-setup-input-receiver.webp)](media/orbita-dec26-69-setup-input-receiver.webp) |

26 декабря 2026 года. В [мастере UEFI](setup.md) на QEMU TCG с OVMF,
GOP 1280 × 800, автомасштаб 1,28, F7 показал факт движения и номер
интерфейса нажатия. [Тест](../scripts/qemu-setup.py) использовал QEMU
USB Mouse и синтетический приёмник без доступа к USB-устройствам хоста.
Интерфейс 0 принадлежит клавиатуре, а интерфейс 1 передаёт отчёты мыши
с 16-битными осями. Это проверка общего формата HID. Физический приёмник
Razer здесь не подключался.

<a id="dec26-gop"></a>

### Два экрана UEFI

| Основной | Продолжение справа |
| --- | --- |
| [![3440×1440](media/orbita-dec26-69-gop-primary.webp)](media/orbita-dec26-69-gop-primary.webp) | [![Справа от ультраширокого](media/orbita-dec26-69-gop-secondary.webp)](media/orbita-dec26-69-gop-secondary.webp) |
| [![3840×2160](media/orbita-dec26-69-gop-4k-primary.webp)](media/orbita-dec26-69-gop-4k-primary.webp) | [![Справа от 4К](media/orbita-dec26-69-gop-4k-secondary.webp)](media/orbita-dec26-69-gop-4k-secondary.webp) |

QEMU TCG x86-64 с двумя независимыми видеоадаптерами, без VirtIO GPU.
Оба выхода используют GOP, масштаб 100%. Верхняя строка снята
с 1600 МиБ ОЗУ, нижняя с 3072 МиБ и файлом `orbita-mode.txt`.
Второй монитор в обоих случаях 1920×1080. [Как повторить](displays.md#выходы-uefi).

<a id="dec26-markdown"></a>

### Чтение Markdown на рабочем столе

| Стартовая инструкция | Правка по Ctrl+M | Прокрутка и команды |
| --- | --- | --- |
| [![Инструкция](media/orbita-dec26-69-md-guide.webp)](media/orbita-dec26-69-md-guide.webp) | [![Исходный текст](media/orbita-dec26-69-md-source.webp)](media/orbita-dec26-69-md-source.webp) | [![Блок команд](media/orbita-dec26-69-md-commands.webp)](media/orbita-dec26-69-md-commands.webp) |

QEMU TCG, x86-64, 4 vCPU, UEFI GOP, 1280×800 при масштабе 100%.
Двойной щелчок открывает локальный файл с рабочего стола тестовой сборки.
Ctrl+M переключает между чтением и правкой. Пробел листает страницу.
Файл открыт без сети. [Описание формата](editor.md#чтение-markdown).

<a id="dec26-hid"></a>

### Клавиатура и мышь через USB

| Два xHCI на ПК | Составной приёмник на ПК | Приёмник и загрузочная флешка Live |
| --- | --- | --- |
| [![Два контроллера USB](media/orbita-dec26-69-hid-desktop.webp)](media/orbita-dec26-69-hid-desktop.webp) | [![Составной USB HID за мостом PCIe](media/orbita-dec26-69-hid-receiver.webp)](media/orbita-dec26-69-hid-receiver.webp) | [![Live с клавиатурой и мышью на контроллере загрузочной флешки](media/orbita-dec26-69-hid-live.webp)](media/orbita-dec26-69-hid-live.webp) |

26 декабря 2026 года. QEMU TCG, 2 vCPU, 768 МиБ, GOP 1920 × 1080.
Сохранены полные кадры после сдвига окна мышью на 160 пикселей вправо.
Команда `usb devices` показывает для [составного приёмника](usb-hid.md#проверка-составного-usb-приёмника)
интерфейс 1, ID 7, длину 9 байтов и оси 16/16. После отключения мыши
тест сдвигает то же окно ещё на 72 пикселя клавиатурой и подключает
обычную USB-мышь. Live работает в памяти, образ USB доступен только
для чтения. Приёмник синтетический, физическая мышь Razer в проверке
не участвовала.

<a id="dec26-apk-https-release"></a>

### Загрузка, уведомление и запуск APK без сети

| Переход на GitHub | Получены байты APK | Уведомление в шторке |
| --- | --- | --- |
| [![Начало навигации](media/orbita-dec26-69-apk-net9-navigation.webp)](media/orbita-dec26-69-apk-net9-navigation.webp) | [![Карточка скачанного приложения](media/orbita-dec26-69-apk-net9-release-offer.webp)](media/orbita-dec26-69-apk-net9-release-offer.webp) | [![Открыть файл или его папку](media/orbita-dec26-69-apk-net9-download-notifications.webp)](media/orbita-dec26-69-apk-net9-download-notifications.webp) |

| Холодный запуск без сети | Долгое нажатие |
| --- | --- |
| [![Запущенный APK](media/orbita-dec26-69-apk-net9-release.webp)](media/orbita-dec26-69-apk-net9-release.webp) | [![Копирование в буфер приложения](media/orbita-dec26-69-apk-net9-long-press.webp)](media/orbita-dec26-69-apk-net9-long-press.webp) |

Телефон 69net9 в QEMU x86-64 сам открыл HTTPS-ссылку на GitHub и получил
пакет Hello World Self-Aware 1.1.0. На стенде использованы два разрешённых
узла и сертификат тестового прокси, как в 69rb. Контрольная загрузка
на хосте подтвердила переход 302, ответ 200 и SHA-256.

После явного сохранения шторка показала путь и действия **Открыть** и
**В папке**. Открытие и закрытие шторки оставили APK неустановленным.
После перехода в карточку и подтверждения установки все 120 512 байт
установленного файла совпали с релизом. Только после остановки гостя
и повторного запуска с тем же диском без сетевой карты тест открыл APK.
Проверены короткое и долгое нажатия, восстановление окна и повторное
сравнение файла. На экране видны версия Orbita 0.1.0 и уровень API 0.
Последний означает отсутствие заявленной полной совместимости с конкретной
версией Android. Итоговые маркеры `X86_64_APK_GITHUB_HTTPS_PASS` и
`X86_64_APK_GITHUB_OFFLINE_REOPEN_PASS`.

<a id="dec26-sview-wrap"></a>

### Перенос текста sView URL opener

| До переноса на 69t | После переноса на 69v |
| --- | --- |
| [![Подсказка обрывается](media/orbita-dec26-69-apk-sview-main.webp)](media/orbita-dec26-69-apk-sview-main.webp) | [![Подсказка полностью в двух строках](media/orbita-dec26-69-apk-sview-wrap.webp)](media/orbita-dec26-69-apk-sview-wrap.webp) |

Телефон 480 × 1040 в QEMU x86-64. Исходный пакет sView URL opener v3
размером 20 814 байт передан по локальному HTTP. После установки гость
отключён от сети и запущен с того же диска. Главное окно теперь показывает
обе строки инструкции. Тест `scripts/qemu-apk-sview.py` проверяет их
отдельно от кнопок выбора типа. Повторно пройдена отправка URL из
редактора с обоими вариантами MIME и возвратом после неподдерживаемого
вызова внешнего проигрывателя. Результат `X86_64_APK_SVIEW_INTERACTIVE_SEND_PASS`.

<a id="dec26-copy-cold"></a>

### CopyText после выключения и загрузки без сети

| Установленный пакет | Выбор в редакторе | Буфер приложения до подтверждения |
| --- | --- | --- |
| [![Установка CopyText](media/orbita-dec26-69-apk-copy-cold-installed.webp)](media/orbita-dec26-69-apk-copy-cold-installed.webp) | [![Редактор нашёл получателя после перезагрузки](media/orbita-dec26-69-apk-copy-cold-picker.webp)](media/orbita-dec26-69-apk-copy-cold-picker.webp) | [![Ответ DEX до копирования в систему](media/orbita-dec26-69-apk-copy-cold-reply.webp)](media/orbita-dec26-69-apk-copy-cold-reply.webp) |

| Введённый текст | Удаление в редакторе | Восстановление из буфера Orbita |
| --- | --- | --- |
| [![До передачи](media/orbita-dec26-69-apk-copy-cold-written.webp)](media/orbita-dec26-69-apk-copy-cold-written.webp) | [![Пустой документ](media/orbita-dec26-69-apk-copy-cold-empty.webp)](media/orbita-dec26-69-apk-copy-cold-empty.webp) | [![После Ctrl+V](media/orbita-dec26-69-apk-copy-cold-pasted.webp)](media/orbita-dec26-69-apk-copy-cold-pasted.webp) |

На телефоне 69u в QEMU x86-64 использован оригинальный пакет
[CopyText 1.0](https://github.com/AbdurazaaqMohammed/CopyText/releases/tag/1.0).
Браузер скачал его с временного HTTP-сервера на хосте. В первой загрузке
пользователь сохранил файл и подтвердил установку. Затем тот же диск
открыли в новом процессе QEMU без сетевой карты. Все 10 128 байт
загрузки и установленной копии совпали с проверенным файлом.

В режиме `--editor` редактор заново нашёл получателя. После подтверждения
кнопкой «Отправить» обработчик DEX вернул `orbita 69`. Отдельная кнопка
«Скопировать» передала эту строку из частного буфера в буфер Orbita.
Тест вернулся в исходный редактор, удалил весь текст и вставил результат
через Ctrl+V. В области 81 × 32 пикселя от точки (13, 110) различий
между исходной и восстановленной строками нет. Буфер хоста не использовался.
Результаты — `X86_64_APK_EDITOR_SEND_PASS`, `X86_64_APK_COPYTEXT_SEND_PASS`
и `X86_64_APK_COPYTEXT_COLD_PASS`.

На отдельном чистом диске повторён запуск из «Приложения → Android»
без редактора. После холодной загрузки доступны ввод строки, отправка,
копирование результата и повторная вставка в пустое поле получателя.
Обе команды в разделе [повторной проверки](apk-share.md#повторная-проверка) используют
изолированную вторую загрузку. Содержимое исходного APK в репозиторий
не добавляется.

<a id="dec26-shortcut"></a>

### Поиск и запуск установленного загрузчика Windows

| Значок из EXE и метка WIN | Открыта карточка личной копии | Результат после нажатия OK |
| --- | --- | --- |
| [![Поиск windows w64devkit в меню](media/orbita-dec26-69-shortcut-search.webp)](media/orbita-dec26-69-shortcut-search.webp) | [![Для запуска нужно явное разрешение](media/orbita-dec26-69-shortcut-review.webp)](media/orbita-dec26-69-shortcut-review.webp) | [![Метка Windows и код 2](media/orbita-dec26-69-shortcut-result.webp)](media/orbita-dec26-69-shortcut-result.webp) |

26 декабря 2026 года. Сборка 69u с пакетом 69b. QEMU TCG, 2 vCPU,
768 МиБ, GOP 1920 × 1080, масштаб 1, без сети. [Проверка](compat.md#проверка-значка-w64devkit-и-запуска-из-поиска)
сверила SHA-256 оригинального `w64devkit.exe` 2.12.1 и байты личной копии.
**Enter** открывает карточку. После отдельного запуска загрузчик
показал диалог о недоступной оболочке и завершился с кодом 2.
Готовность всей цепочки инструментов W64DevKit этим не подтверждена.

<a id="dec26-apk-sview"></a>

### Поделиться ссылкой с sView URL opener

| Установка | Открытие с рабочего стола | Выбор получателя в редакторе |
| --- | --- | --- |
| [![Подписанный APK](media/orbita-dec26-69-apk-sview-installed.webp)](media/orbita-dec26-69-apk-sview-installed.webp) | [![Первый запуск MAIN](media/orbita-dec26-69-apk-sview-main.webp)](media/orbita-dec26-69-apk-sview-main.webp) | [![Выбор приложения](media/orbita-dec26-69-apk-sview-picker.webp)](media/orbita-dec26-69-apk-sview-picker.webp) |

| Проверка строки | Два действия из DEX | Отсутствует приложение sView |
| --- | --- | --- |
| [![Подтверждение передачи строки](media/orbita-dec26-69-apk-sview-typed.webp)](media/orbita-dec26-69-apk-sview-typed.webp) | [![Действия для изображения и видео](media/orbita-dec26-69-apk-sview-sent.webp)](media/orbita-dec26-69-apk-sview-sent.webp) | [![Уведомление об отсутствии получателя](media/orbita-dec26-69-apk-sview-image.webp)](media/orbita-dec26-69-apk-sview-image.webp) |

Проверен [релиз v3](https://github.com/JackDesBwa/sViewURL/releases/tag/v3)
приложения `org.desbwa.sviewurl`. Исходный [APK](https://github.com/JackDesBwa/sViewURL/releases/download/v3/sViewURL.apk)
весит 20 814 байт. В нём DEX 035, 6 классов и 44 ссылки на методы.
SHA-256 файла `a68501fd8a7fef120bc2b6dc122f0bb8eb7924679ed1b12a45b1547cf85b8950`.
SHA-256 сертификата `f04f50ee6bf2e3e70d6621beeb4651260cb72fcb95f37f0d898121f1b5dd4897`.

Сборка 69t, QEMU x86-64, 2 vCPU, 480×1040. Android apksig проверил
подпись. Браузер Orbita скачал APK с временного HTTP-сервера на хосте.
Установщик проверил подпись v2. Содержимое загрузки и установленной
копии совпало с файлом релиза побайтно. Для запуска гостя перезагрузили
с отключённой сетевой картой. При открытии с рабочего стола получена
инструкция. На кадре 69t длинный текст обрезан справа.

После выделения `https://example.org/` в редакторе, Ctrl+E, выбора
приложения и подтверждения DEX получил `ACTION_SEND` с `EXTRA_TEXT`.
Вызваны оба [обработчика](https://github.com/JackDesBwa/sViewURL/blob/v3/src/main/java/org/desbwa/sviewurl/MainActivity.java).
Каждый запрашивает конкретный компонент отдельного приложения
`com.sview`. Оно отсутствует, поэтому Orbita сообщила об ошибке,
оставила кнопки доступными и никому не передала ссылку.
Просмотр изображения и воспроизведение видео этим тестом не проверяются.

```sh
python3 -B scripts/qemu-apk-sview.py --download --out target/apk-sview \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

Для локальных копий замените `--download` на `--apk /path/to/sViewURL.apk
--apksig /path/to/apksig.jar`. Флаг `--verify-only` выполняет только проверку
релиза. Результаты полного прогона в журнале — `SVIEW_SIGNATURE_V2_PASS`
и `X86_64_APK_SVIEW_INTERACTIVE_SEND_PASS`.

<a id="dec26-webcam"></a>

### Камера на сайте HTTPS

[Как работает разрешение](browser-camera.md). Виртуальная камера
посылает оригинальную тестовую последовательность. Страница проверяет
JPEG, не отправляя его на сервер.

| Разрешение | Предпросмотр | Камера остановлена |
| --- | --- | --- |
| [![Разрешить камеру](media/orbita-dec26-69-webcam-ask.webp)](media/orbita-dec26-69-webcam-ask.webp) | [![Просмотр на телефоне](media/orbita-dec26-69-webcam-live.webp)](media/orbita-dec26-69-webcam-live.webp) | [![Остановка на телефоне](media/orbita-dec26-69-webcam-stopped.webp)](media/orbita-dec26-69-webcam-stopped.webp) |

| На ПК | После отзыва |
| --- | --- |
| [![Просмотр на ПК](media/orbita-dec26-69-webcam-desktop.webp)](media/orbita-dec26-69-webcam-desktop.webp) | [![Остановка на ПК](media/orbita-dec26-69-webcam-desktop-stop.webp)](media/orbita-dec26-69-webcam-desktop-stop.webp) |

<a id="dec26-apk-pin"></a>

### Обработчики на телефоне 69s

| Вспомнить | Второй экран | После снятия привязки |
| --- | --- | --- |
| [![Закреплённое значение «Север»](media/orbita-dec26-69-apk-pin-recalled.webp)](media/orbita-dec26-69-apk-pin-recalled.webp) | [![Вторая Activity «Юг»](media/orbita-dec26-69-apk-pin-detail.webp)](media/orbita-dec26-69-apk-pin-detail.webp) | [![Отключённая кнопка](media/orbita-dec26-69-apk-pin-detached.webp)](media/orbita-dec26-69-apk-pin-detached.webp) |

26 декабря 2026 года [проверка в QEMU x86-64](../scripts/qemu-apk-pin.py)
загрузила через браузер с локального HTTP-сервера и установила 12 624 байта
`Pin.apk`. После «Закрепить текст» и «Вспомнить» над полем появилось
слово «Север». «Подробнее» открыло второй экран, «Назад» восстановило
первый. После отмены закрепления повторное нажатие «Вспомнить»
не изменило текст. Обе копии APK на диске совпали с исходным файлом.
Получен `X86_64_APK_CLICK_LISTENERS_PASS`.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-pin.py --out target/apk-pin \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

<a id="dec26-portable"></a>

### Программы Linux и Windows в одном профиле

| Перед установкой | Список программ | После перезагрузки | После удаления xxd |
| --- | --- | --- | --- |
| [![Подтверждение установки gunzip](media/orbita-dec26-69-portable-confirm.webp)](media/orbita-dec26-69-portable-confirm.webp) | [![Linux gunzip и Windows xxd](media/orbita-dec26-69-portable-both.webp)](media/orbita-dec26-69-portable-both.webp) | [![Обе программы завершились с кодом 0](media/orbita-dec26-69-portable-output.webp)](media/orbita-dec26-69-portable-output.webp) | [![Удалена только личная копия xxd](media/orbita-dec26-69-portable-removed.webp)](media/orbita-dec26-69-portable-removed.webp) |

26 декабря 2026 года. Сборка 69s с пакетом 69b, QEMU TCG,
2 vCPU, 768 МиБ, GOP 1920 × 1080, масштаб 1, без сети.
[Установка](compat.md#проверка-установки-и-удаления) сохраняет копию
для текущего пользователя. Запуск требует отдельной команды.
После перезагрузки `gunzip` из Debian распаковал gzip,
а `xxd.exe` из W64DevKit восстановил байты по шестнадцатеричному тексту.
[Проверка](../scripts/qemu-compat-portable.py) сравнила оба результата
с эталонами и подтвердила, что удаление копии `xxd.exe` сохранило
оба исходника и установленный `gunzip.elf`.

<a id="dec26-setup"></a>

### Демо и установка с загрузочной флешки

| Выбор режима | Размер разделов | Подтверждение диска |
| --- | --- | --- |
| [![Экран выбора режима](media/orbita-dec26-69-setup-welcome.webp)](media/orbita-dec26-69-setup-welcome.webp) | [![Расчёт разделов](media/orbita-dec26-69-setup-partitions.webp)](media/orbita-dec26-69-setup-partitions.webp) | [![Подтверждение перед записью](media/orbita-dec26-69-setup-confirm.webp)](media/orbita-dec26-69-setup-confirm.webp) |
| Проверка секторов | Вход после отключения USB | Терминал на установленной системе |
| [![Проверка диска](media/orbita-dec26-69-setup-scanning.webp)](media/orbita-dec26-69-setup-scanning.webp) | [![Вход](media/orbita-dec26-69-setup-login.webp)](media/orbita-dec26-69-setup-login.webp) | [![Запуск терминала](media/orbita-dec26-69-setup-terminal.webp)](media/orbita-dec26-69-setup-terminal.webp) |

| Демо с установочной флешки | Отказ на занятом диске |
| --- | --- |
| [![Демо в ОЗУ](media/orbita-dec26-69-setup-demo.webp)](media/orbita-dec26-69-setup-demo.webp) | [![Сектора с данными](media/orbita-dec26-69-setup-rejected.webp)](media/orbita-dec26-69-setup-rejected.webp) |

26 декабря 2026 года. QEMU TCG и OVMF, GOP 1280 × 800 для
[мастера](setup.md), 1920 × 1080 для рабочего стола, масштаб 1. Для [проверки](../scripts/qemu-setup.py) использовались четыре
виртуальных диска, два SATA, NVMe и virtio-blk. Демо оставило счётчики операций с внутренними
дисками без изменений. На занятом диске ни один сектор не был записан.
После установки на чистый диск Orbita загрузилась без флешки и с новым
хранилищем переменных UEFI. Проверены вход с PIN и запуск терминала.
Для проверки на физическом оборудовании понадобится отдельное испытание.

<a id="dec26-apk-archive"></a>

### Из «Загрузок» через «Обзор APK» к запуску без сети

| Выбор файла системой | Передача копии | ID и версия в приложении |
| --- | --- | --- |
| [![Выбор APK](media/orbita-dec26-69-apk-archive-choose.webp)](media/orbita-dec26-69-apk-archive-choose.webp) | [![Запрос на передачу копии](media/orbita-dec26-69-apk-archive-confirm.webp)](media/orbita-dec26-69-apk-archive-confirm.webp) | [![Метаданные в Activity](media/orbita-dec26-69-apk-archive-metadata.webp)](media/orbita-dec26-69-apk-archive-metadata.webp) |

| Проверка в установщике | После перезапуска без сети | Долгое нажатие |
| --- | --- | --- |
| [![Карточка установки](media/orbita-dec26-69-apk-archive-review.webp)](media/orbita-dec26-69-apk-archive-review.webp) | [![Оригинальный Hello World Self-Aware](media/orbita-dec26-69-apk-archive-open.webp)](media/orbita-dec26-69-apk-archive-open.webp) | [![Уведомление APK](media/orbita-dec26-69-apk-archive-toast.webp)](media/orbita-dec26-69-apk-archive-toast.webp) |

26 декабря 2026 года на 69r в QEMU x86-64 браузер телефона получил
с локального HTTP-сервера оригинал Hello World Self-Aware (120 512 байт)
и тестовое приложение «Обзор APK» (12 557 байт). Отмена первого запроса
оставила установщик закрытым. После второго запроса «Обзор APK»
показал ID и версию 1.1.0. Переход к системной карточке ничего не записал
до нажатия **Установить**.

После перезагрузки с тем же диском без сетевого адаптера первое нажатие
на ярлык открыло карточку приложения. Кнопка **Открыть** запустила
оригинальный код DEX. Приложение отличило короткое касание от удержания
и записало текст в свой частный буфер. После исчезновения уведомления
сценарий снова сравнил все байты APK с исходным релизом. Проверка
`X86_64_APK_ARCHIVE_LOCAL_HTTP_OFFLINE_OPEN_PASS` прошла.

<a id="dec26-github-apk"></a>

### Загрузка APK с GitHub по HTTPS

| Прежнее имя на 69ra | Имя из исходной ссылки на 69rb | Установленное приложение |
| --- | --- | --- |
| [![Идентификатор раздачи](media/orbita-dec26-69-apk-github-before.webp)](media/orbita-dec26-69-apk-github-before.webp) | [![Исходное имя файла](media/orbita-dec26-69-apk-github-name.webp)](media/orbita-dec26-69-apk-github-name.webp) | [![Установленный пакет](media/orbita-dec26-69-apk-github-installed.webp)](media/orbita-dec26-69-apk-github-installed.webp) |

26 декабря 2026 года браузер Orbita Phone самостоятельно скачал
[Hello World Self-Aware 1.1.0](apk-release.md) из публичного релиза.
После перенаправления с `github.com` на `release-assets.githubusercontent.com`
карточка сохранила имя `HelloWorldSelfAware-1.1.0-android.apk`.
На диске система выбрала своё имя `Загрузки/Orbita-1.apk`. Только после
проверки подписи v2 и нажатия **Установить** появился файл
`Android/com.appliberated.helloworldselfaware.apk`. Обе копии точно совпали
с контрольными 120 512 байтами релиза.

В QEMU x86-64 использовалась отдельная тестовая сборка 69rb с доверенным
сертификатом сетевого прокси стенда и списком из двух разрешённых узлов.
Этот сертификат не входит в обычную сборку. Приложение на сетевом образе
не запускалось. Проверка `X86_64_APK_GITHUB_HTTPS_PASS` завершилась на
карточке установленного пакета.

<a id="dec26-pe-wizard"></a>

### Диалог Windows меняет страницы по командам пользователя

| Список компонентов, макет 104 | Каталог, макет 103 | Выход после Cancel |
| --- | --- | --- |
| [![Шаблон со списком в NSIS](media/orbita-dec26-69-wizard-list.webp)](media/orbita-dec26-69-wizard-list.webp) | [![Шаблон поля и кнопки в NSIS](media/orbita-dec26-69-wizard-directory.webp)](media/orbita-dec26-69-wizard-directory.webp) | [![Код 0 за 662 шага](media/orbita-dec26-69-wizard-exit.webp)](media/orbita-dec26-69-wizard-exit.webp) |

26 декабря 2026 года, сборка 69qa. QEMU TCG, 2 vCPU, 768 МиБ,
GOP 1920 × 1080, масштаб 1, сеть выключена. [Программа просмотра
интерфейсов NSIS](compat.md#проверка-на-программе-nsis) собрана из
исходных файлов проекта с точкой входа на Rust. Её оконная процедура
получает нажатия Next, Back и Cancel и выбирает страницу. Содержимое
шаблонов доступно для просмотра. Установка через NSIS пока не
поддерживается. [Проверка](../scripts/qemu-compat-window.py) сравнивает
номер страницы, изменение области предпросмотра и результат выполнения.

<a id="dec26-pypi-context"></a>

### Контекстное меню на живой странице PyPI

| Действие | Меню открыто | После закрытия |
| --- | --- | --- |
| Правая кнопка, ПК | [![Меню ссылок, ПК](media/orbita-dec26-69-pypi-pc-menu.webp)](media/orbita-dec26-69-pypi-pc-menu.webp) | [![Страница на ПК](media/orbita-dec26-69-pypi-pc-new.webp)](media/orbita-dec26-69-pypi-pc-new.webp) |
| Удержание, телефон | [![Меню ссылок, телефон](media/orbita-dec26-69-pypi-phone-menu.webp)](media/orbita-dec26-69-pypi-phone-menu.webp) | [![Страница на телефоне](media/orbita-dec26-69-pypi-phone-new.webp)](media/orbita-dec26-69-pypi-phone-new.webp) |

[Измерения и условия теста](browser-performance.md#контроль-открытой-страницы-в-госте).
В каждом госте начальные сценарии завершились без ошибок. Прокси отклонил
10 из 23 запросов, в том числе сторонние изображения.

<a id="dec26-apk-adaptive"></a>

### Адаптивный значок DocumentsUI Shortcut

| Рабочий стол | Карточка приложения |
| --- | --- |
| [![Ярлык с папкой](media/orbita-dec26-69-apk-adaptive-launcher.webp)](media/orbita-dec26-69-apk-adaptive-launcher.webp) | [![Карточка с папкой](media/orbita-dec26-69-apk-adaptive-review.webp)](media/orbita-dec26-69-apk-adaptive-review.webp) |

В повторном прогоне на 69p в обоих местах видна синяя иконка из ресурсов
самого APK. Метка APK в правом нижнем углу отличает ярлык Android от
встроенного Проводника в доке. После запуска вторая проверка завершилась
`X86_64_APK_DOCUMENTS_CONTRACT_PASS`. При попиксельном сравнении кадров
Проводника все отличия остались внутри строки состояния, на высоте
от 16 до 33 пикселей включительно.

<a id="dec26-apk-documents"></a>

### DocumentsUI Shortcut 1.0.8 открывает Проводник

| Установленный APK | Подтверждение пользователя | Домашняя папка |
| --- | --- | --- |
| [![Проверенная подпись](media/orbita-dec26-69-apk-documents-review.webp)](media/orbita-dec26-69-apk-documents-review.webp) | [![Выбор пользователя](media/orbita-dec26-69-apk-documents-permission.webp)](media/orbita-dec26-69-apk-documents-permission.webp) | [![Проводник](media/orbita-dec26-69-apk-documents-files.webp)](media/orbita-dec26-69-apk-documents-files.webp) |

26 декабря 2026 года на телефоне 69o в QEMU x86-64 браузер получил
152 813 байт оригинального выпуска. Проверены подписи Android v2/v3
на хосте и v2 в самом госте. После установки виртуальный телефон
запустили повторно с тем же диском без сетевого адаптера. Код DEX
вызвал DocumentsContract. После отдельного нажатия **Открыть**
появился системный Проводник Orbita. Сравнение двух кадров 480 × 1040
с прямым запуском из дока выявило различия только в строке состояния
с часами и индикатором сети. Копии APK в загрузках и каталоге приложений
побайтно совпали с исходным файлом. Получены `DOCUMENTS_SIGNATURE_V2_V3_PASS`
и `X86_64_APK_DOCUMENTS_CONTRACT_PASS`.

<a id="dec26-pe-launcher"></a>

### Загрузчик W64DevKit обрабатывает отказ запуска оболочки

| Диалог оригинального загрузчика | Результат после нажатия OK |
| --- | --- |
| [![Сообщение W64DevKit об ошибке запуска оболочки](media/orbita-dec26-69-launcher.webp)](media/orbita-dec26-69-launcher.webp) | [![Выход с кодом 2 за 5136 шагов](media/orbita-dec26-69-launcher-exit.webp)](media/orbita-dec26-69-launcher-exit.webp) |

26 декабря 2026 года, сборка 69md. QEMU TCG, 2 vCPU, 768 МиБ, GOP
1920 × 1080, масштаб 1. Сам [загрузчик 2.12.1](compat.md#окно-исходного-загрузчика-w64devkit)
запрашивает диалог `USER32` после отказа `CreateProcessW`. Проверена
обработка ошибки, запуск `bin/sh.exe` ещё недоступен. [Сценарий](../scripts/qemu-compat-window.py)
работает без сети с проверкой SHA-256 входного файла.

<a id="dec26-apk-catalog"></a>

### Результат в гостевой системе

| Системный запрос | Собственная запись | Второй установленный APK |
| --- | --- | --- |
| [![Согласие](media/orbita-dec26-69-apk-catalog-permission.webp)](media/orbita-dec26-69-apk-catalog-permission.webp) | [![Catalog](media/orbita-dec26-69-apk-catalog-owner.webp)](media/orbita-dec26-69-apk-catalog-owner.webp) | [![Hello World Self-Aware](media/orbita-dec26-69-apk-catalog-other.webp)](media/orbita-dec26-69-apk-catalog-other.webp) |

26 декабря 2026 года на телефоне 69n в QEMU x86-64 после
подтверждения Catalog увидел две записи. Кнопка переключила
`dev.orbita.catalog` версии 1.0 на `com.appliberated.helloworldselfaware`
версии 1.1.0 и обратно. Для второго приложения в этом прогоне
вместо локализованного названия выведен ID. Сценарий сравнил байты
установленных APK с исходными файлами и проверил, что браузер
выполнил единственный запрос `/catalog.apk`. Получен
`X86_64_APK_PACKAGE_MANAGER_PASS`.

<a id="dec26-webm"></a>

### WebM по прямой ссылке в интернете

[Контрольный ролик WPT](browser-performance.md#воспроизведение-webm)
из десяти секунд белого поля без звука. На телефоне в трёх кадрах
видны начало, движение шкалы и возврат к кнопке воспроизведения.

| До нажатия | Воспроизведение | Конец |
| --- | --- | --- |
| [![Начало](media/orbita-dec26-69-webm-phone-start.webp)](media/orbita-dec26-69-webm-phone-start.webp) | [![Воспроизведение](media/orbita-dec26-69-webm-phone.webp)](media/orbita-dec26-69-webm-phone.webp) | [![Конец](media/orbita-dec26-69-webm-phone-end.webp)](media/orbita-dec26-69-webm-phone-end.webp) |

[![Воспроизведение той же ссылки на компьютере](media/orbita-dec26-69-webm-pc.webp)](media/orbita-dec26-69-webm-pc.webp)

<a id="dec26-pe-dialog"></a>

### Кнопки Orbita передают ответ программе Windows

| Окно программы | После нажатия OK |
| --- | --- |
| [![Запрос тестового PE32+](media/orbita-dec26-69-dialog.webp)](media/orbita-dec26-69-dialog.webp) | [![Возврат в приложение после OK](media/orbita-dec26-69-dialog-ok.webp)](media/orbita-dec26-69-dialog-ok.webp) |

Сборка 69m от 26 декабря 2026 года. QEMU TCG, 2 vCPU, 768 МиБ,
программный GOP 1920 × 1080, масштаб 1. Диалог создаёт вызов
[`MessageBoxW` в тестовой программе](../crates/orbita-compat/tests/examples/window.rs).
При нажатии OK программа завершилась с кодом 0 и вывела `6 x 7 = 42`.
Проверена и ветвь «Отмена» с кодом 2. Оба результата скопированы
в терминал и побайтно сверены с данными на временном диске.
[Сценарий](../scripts/qemu-compat-window.py) не подключает сеть.

<a id="dec26-apk-preview"></a>

### Изображение в гостевой системе

| `ImageView.setImageURI` | `BitmapFactory.decodeStream` и `Bitmap.getPixel` |
| --- | --- |
| [![Фото из URI](media/orbita-dec26-69-apk-preview-uri.webp)](media/orbita-dec26-69-apk-preview-uri.webp) | [![Размер и канал R](media/orbita-dec26-69-apk-preview-bitmap.webp)](media/orbita-dec26-69-apk-preview-bitmap.webp) |

26 декабря 2026 года на телефоне 69m в QEMU x86-64 через браузер
установлен `Preview.apk`. Оба пути показали `Glacier.png` на экране
480 × 1040. Для каждого кадра сценарий сравнил с оригиналом
область фото 341 × 192 пикселя. Наибольшая из средних абсолютных
ошибок трёх цветовых каналов составила 0,35 по шкале 0–255.
Второй путь вывел в Activity исходное разрешение **960 × 540**
и красный канал **R 4**. Получены `X86_64_APK_BITMAP_FACTORY_PASS`
и `X86_64_APK_GET_CONTENT_PASS`.

<a id="dec26-web-download"></a>

### От веб-загрузки к сохранённому файлу

[Два гостя с доступом к сети](browser-performance.md#файл-из-публичного-репозитория)
скачали с `files.pythonhosted.org` одну и ту же сборку pip 25.3.
После проверки файла на диске тест нажал «Открыть папку».

| В браузере на ПК | Проводник на ПК |
| --- | --- |
| [![Завершённая загрузка и уведомление](media/orbita-dec26-69-download-pc.webp)](media/orbita-dec26-69-download-pc.webp) | [![Файл в папке загрузок ПК](media/orbita-dec26-69-download-pc-folder.webp)](media/orbita-dec26-69-download-pc-folder.webp) |

| В браузере на телефоне | Проводник на телефоне |
| --- | --- |
| [![Сохранённый файл на телефоне](media/orbita-dec26-69-download-phone.webp)](media/orbita-dec26-69-download-phone.webp) | [![Файл в загрузках телефона](media/orbita-dec26-69-download-phone-folder.webp)](media/orbita-dec26-69-download-phone-folder.webp) |

<a id="dec26-apk-content"></a>

### Фотография и видео в гостевой системе

| Выбор фото | Подтверждение | Чтение PNG | Чтение AVI |
| --- | --- | --- | --- |
| [![Фотографии](media/orbita-dec26-69-apk-content-picker.webp)](media/orbita-dec26-69-apk-content-picker.webp) | [![Имя файла и получатель](media/orbita-dec26-69-apk-content-confirm.webp)](media/orbita-dec26-69-apk-content-confirm.webp) | [![Первые байты PNG](media/orbita-dec26-69-apk-content-photo.webp)](media/orbita-dec26-69-apk-content-photo.webp) | [![Первые байты AVI](media/orbita-dec26-69-apk-content-movie.webp)](media/orbita-dec26-69-apk-content-movie.webp) |

26 декабря 2026 года на телефоне 69l в QEMU x86-64 проверена
установка `Attachment.apk` из браузера. Первая попытка вернула
[«Выбор отменён»](media/orbita-dec26-69-apk-content-cancelled.webp).
Затем пользовательские подтверждения позволили DEX прочитать
`Glacier.png` размером 170 438 байт и `Spiral.avi` размером
134 046 байт. Размеры и первые четыре байта в Activity совпали
с источниками. Проверка исходных файлов на диске после обоих
действий дала побайтовое совпадение. Получен `X86_64_APK_GET_CONTENT_PASS`.

<a id="dec26-apk-keys"></a>

### Проверка в гостевой системе

| Стрелка вправо | Стрелка вверх | Enter |
| --- | --- | --- |
| [![Первое нажатие, код 22](media/orbita-dec26-69-apk-pad-right.webp)](media/orbita-dec26-69-apk-pad-right.webp) | [![Второе нажатие, код 19](media/orbita-dec26-69-apk-pad-up.webp)](media/orbita-dec26-69-apk-pad-up.webp) | [![Третье нажатие, код 66](media/orbita-dec26-69-apk-pad-enter.webp)](media/orbita-dec26-69-apk-pad-enter.webp) |

26 декабря 2026 года телефон 69k в QEMU x86-64 скачал через
браузер и установил `Pad.apk` размером 8 396 байт. Между двумя
стрелками сценарий нажал `Q`. Область ответа осталась неизменной.
После отпускания Enter счётчик показал три нажатия. Получены
`X86_64_APK_WEB_PASS` и `X86_64_APK_KEYS_PASS`.

<a id="dec26-apk-camera"></a>

### Из видоискателя в Android Activity

| Запрос доступа | Проверка кадра | ImageView в APK |
| --- | --- | --- |
| [![Доступ к камере](media/orbita-dec26-69-apk-camera-permission.webp)](media/orbita-dec26-69-apk-camera-permission.webp) | [![Подтверждение одной миниатюры](media/orbita-dec26-69-apk-camera-confirm.webp)](media/orbita-dec26-69-apk-camera-confirm.webp) | [![Снимок в приложении](media/orbita-dec26-69-apk-camera-result.webp)](media/orbita-dec26-69-apk-camera-result.webp) |

26 декабря 2026 года, сборка 69j, QEMU x86-64, два vCPU, 480×1040.
В браузере гостя скачан и установлен тестовый APK размером 12 557 байт.
До выдачи согласия, в том числе [после отказа](media/orbita-dec26-69-apk-camera-denied.webp),
VirtIO-датчик не получил ни одного запроса. После разрешения и до
остановки видоискателя поступило 275 запросов. После нажатия «Снять»
новых запросов не было. Число запросов зависит от длительности просмотра.

Сценарий сравнил область фото с известным JPEG из Spiral. По каждому
цветовому каналу вычислена средняя абсолютная разница. Максимум из
трёх значений равен 0,40 при подтверждении и 0,65 в Activity по
шкале от 0 до 255. В журнале получен `X86_64_APK_CAMERA_PASS`.

<a id="dec26-pe64"></a>

### Две утилиты Windows в терминале Orbita

| Преобразование данных | Сведения о пакете |
| --- | --- |
| [![xxd.exe кодирует данные и восстанавливает строку](media/orbita-dec26-69-xxd.webp)](media/orbita-dec26-69-xxd.webp) | [![pkg-config.exe показывает свою версию и путь поиска](media/orbita-dec26-69-config.webp)](media/orbita-dec26-69-config.webp) |

Сборки 69id и 69jd от 26 декабря 2026 года. QEMU TCG x86-64, 2 vCPU,
768 МиБ, программный GOP 1920 × 1080, масштаб 1. В [сценарии
проверки](../scripts/qemu-compat-upstream.py) выполнены два исходных
PE32+ из W64DevKit 2.12.1. `xxd.exe` получил 27 байт через stdin,
выдал четыре строки шестнадцатеричных цифр и отдельно восстановил
`Orbita · Windows`. `pkg-config.exe` сообщил версию 0.35.0 и путь
поиска в виртуальном окружении. Результаты прочитаны с тестового
диска. Повторные интерактивные вызовы завершились с ожидаемыми
кодами. [Границы адаптера Windows](compat.md#abi-windows) включают
проверки исполнения, памяти и доступа к данным.

<a id="dec26-editor-share"></a>

### Из редактора Orbita в CopyText

| Выбор в редакторе | Ответ приложения | Проверка вставки |
| --- | --- | --- |
| [![Выделенная строка и получатель](media/orbita-dec26-69-apk-editor-picker.webp)](media/orbita-dec26-69-apk-editor-picker.webp) | [![Приватный ответ CopyText](media/orbita-dec26-69-apk-editor-reply.webp)](media/orbita-dec26-69-apk-editor-reply.webp) | [![Вставка в пустое поле](media/orbita-dec26-69-apk-editor-paste.webp)](media/orbita-dec26-69-apk-editor-paste.webp) |

Сборка 69i, QEMU x86-64, 2 vCPU, 480×1040. Браузер скачал CopyText
с локального сервера. Сценарий `qemu-apk-share.py --editor` установил
исходный APK размером 10 128 байт, вернулся на домашний экран и открыл
редактор. После Ctrl+A и Ctrl+E, выбора приложения и подтверждения
DEX получил строку `orbita 69`. После отдельной команды копирования
Ctrl+V вернул ту же строку. В журнале отмечены `X86_64_APK_EDITOR_SEND_PASS`
и `X86_64_APK_COPYTEXT_SEND_PASS`.

<a id="dec26-apk-ec"></a>

### Проверка ECDSA на телефоне

| Сертификат P-256 | Выбор остановки |
| --- | --- |
| [![Проверка сертификата](media/orbita-dec26-69-apk-ec-review.webp)](media/orbita-dec26-69-apk-ec-review.webp) | [![Сохранённая остановка](media/orbita-dec26-69-apk-ec-choice.webp)](media/orbita-dec26-69-apk-ec-choice.webp) |

Сборка 69h от 26 декабря 2026 года, QEMU x86-64, 2 vCPU, 480×1040.
В прогоне `python3 scripts/qemu-apk-web.py --ecdsa` гостевой браузер
скачал `Transit-EC.apk` с локального HTTP-сервера. Обе копии по 12 557
байт совпали с подписанным оригиналом. После проверки подписи в самой
ОС и явной установки запущенная Activity сохранила выбор «Marina»
в своих настройках на диске OrbitaFS. Пройдены `X86_64_APK_WEB_PASS`
и `X86_64_APK_ECDSA_PASS`.

<a id="dec26-browser-css"></a>

## 26 декабря 2026 года · Резервная страница PyPI

| ПК | Телефон |
|---|---|
| ![Заголовок Requests и ссылки на ПК](media/orbita-dec26-desktop-browser-css.webp) | ![Пиктограммы и навигация на телефоне](media/orbita-dec26-phone-browser-css.webp) |

`scripts/qemu-web.py --pypi` загружает настоящие HTML и CSS страницы
Requests через временный HTTP-сервер. На втором снимке добавлен `--phone`.
В обоих гостях отключены скрипты и изображения. Жёлтое предупреждение
приходит из разметки `noscript` сайта.

<a id="dec26-apk-web"></a>

### Android WebView в госте

| QRMan, внешний адрес | Open Web, локальная страница | Ответ Android |
| --- | --- | --- |
| [![Адрес QRMan](media/orbita-dec26-69-apk-qrman.webp)](media/orbita-dec26-69-apk-qrman.webp) | [![Страница в мобильном приложении](media/orbita-dec26-69-apk-web-surface.webp)](media/orbita-dec26-69-apk-web-surface.webp) | [![Сообщение Activity](media/orbita-dec26-69-apk-web-callback.webp)](media/orbita-dec26-69-apk-web-callback.webp) |

Сборка 69g от 26 декабря 2026 года, QEMU x86-64, 2 vCPU, 480×1040.
[Два гостевых прогона](apk-webview.md). QRMan получил отказ при запросе
доступа к внешнему сайту. В Open Web JavaScript запросил ответ локального
сервера, после чего DEX добавил префикс «Android · » и показал Toast.

<a id="dec26-apk-share"></a>

### CopyText без отдельного ярлыка

В сборке 69f Orbita Phone проверено подлинное приложение
[CopyText 1.0](https://github.com/AbdurazaaqMohammed/CopyText/releases/tag/1.0).
Оно не объявляет экран для запуска из меню. После установки в карточке
доступна кнопка **Поделиться…**. Введите строку, нажмите **Отправить**.
Только тогда срабатывает Android `ACTION_SEND`. Результат можно отклонить
или перенести в системный буфер отдельной кнопкой **Скопировать**.

| Подпись и фильтр | Результат DEX | Проверка вставки |
| --- | --- | --- |
| [![CopyText в установщике](media/orbita-dec26-69-apk-copy-review.webp)](media/orbita-dec26-69-apk-copy-review.webp) | [![Ответ CopyText](media/orbita-dec26-69-apk-copy-reply.webp)](media/orbita-dec26-69-apk-copy-reply.webp) | [![Проверка через Ctrl+V](media/orbita-dec26-69-apk-copy-paste.webp)](media/orbita-dec26-69-apk-copy-paste.webp) |

Сборка 69f, 26 декабря 2026 года. QEMU x86-64, 2 vCPU, программная
отрисовка, virtio-2d, 480×1040. [Проверка](apk-share.md) сверяет байты
с оригиналом APK и повторную вставку текста в том же госте.

<a id="dec26-scope"></a>

## 26 декабря 2026 года · Инспектор JavaScript в точке остановки

| ПК | Телефон |
|---|---|
| ![Активная функция, аргументы и результат](media/orbita-dec26-desktop-browser-stack.webp) | ![Код и прокручиваемый стек под ним](media/orbita-dec26-phone-browser-stack.webp) |

Снимки QEMU x86_64 с 768 МиБ памяти. Оба гостя показывают вызов
`station` из `refresh`. На ПК видны все пять значений, в том числе
`metres = 6`. На телефоне список прокручивается. Шаги воспроизводит
`scripts/qemu-web.py --stack` с добавлением `--phone` для телефона.

<a id="dec26-pypi"></a>

## 26 декабря 2026 года · Страница Requests в браузере

| ПК | Телефон |
|---|---|
| ![Заголовок Requests в окне](media/orbita-dec26-desktop-browser-pypi.webp) | ![Страница с поиском и списком разделов](media/orbita-dec26-phone-browser-pypi.webp) |

Две сборки x86_64 в QEMU с 768 МиБ памяти. В каждом госте браузер
получил 338 492 байта HTML и 218 148 байт CSS от локального сервера
`scripts/qemu-web.py --pypi`. Для телефона добавлен `--phone`.
Сервер возвращает исходные файлы PyPI без переписывания вёрстки.
Отключён JavaScript, о чём сообщает сама страница. У встроенного
шрифта отсутствуют некоторые символы, видны лишние маркеры списка.

<a id="dec26-apk-update"></a>

### Подписанное обновление сохраняет заметку

| Jot 1.0 | Подтверждение 1 → 2 | Jot 2.0 |
| --- | --- | --- |
| [![Полный отпечаток сертификата](media/orbita-dec26-69-apk-verified.webp)](media/orbita-dec26-69-apk-verified.webp) | [![Тот же сертификат, новая версия](media/orbita-dec26-69-apk-upgrade.webp)](media/orbita-dec26-69-apk-upgrade.webp) | [![Сохранённая заметка в обновлённой программе](media/orbita-dec26-69-apk-restored.webp)](media/orbita-dec26-69-apk-restored.webp) |

Сборка 69e, 26 декабря 2026 года. Orbita Phone, QEMU x86-64, 2 vCPU,
программная отрисовка, virtio-2d, 480×1040, масштаб 100%.
Между установками был холодный старт с тем же временным томом.
[Сценарий](apk-signatures.md) сверил оба APK и привязку настроек
к новой версии, затем открыл заметку «12 345» в Activity.

<a id="dec26-sdk-js"></a>

## 26 декабря 2026 года · Гостевой процесс SDK Browser

![JavaScript новой страницы вычислил длину пути и обновил DOM](media/orbita-dec26-sdk-runtime.webp)

Кадр QMP с ПК в QEMU TCG, четыре vCPU, 768 МиБ и GOP 1920 × 1080.
Запущен пакет `browser.orbpkg`. Карточку обновляет сценарий второго
документа после перехода клавишами Tab и Enter. Сценарий также проверяет,
что изменения прототипа из предыдущей страницы не сохранились.

<a id="dec26-theatre"></a>

## 26 декабря 2026 года · Полноэкранное видео в браузере

| До нажатия | После нажатия |
|---|---|
| ![Страница с роликом в окне](media/orbita-dec26-desktop-theatre-inline.webp) | ![Источник и выход с ПК](media/orbita-dec26-desktop-theatre-fullscreen.webp) |
| ![Страница с роликом на телефоне](media/orbita-dec26-phone-theatre-inline.webp) | ![Выход движением вниз на телефоне](media/orbita-dec26-phone-theatre-fullscreen.webp) |

Снимки QMP с двух гостевых сборок x86_64 в QEMU TCG, четыре vCPU,
768 МиБ. На ПК используется GOP 1920 × 1080, на телефоне virtio-vga
480 × 1040. В кадре исходный ролик 192 × 108. Поля вокруг видео
сохраняют пропорции в портретном режиме. Для повтора используется
`scripts/qemu-web.py --theatre` с добавлением `--phone` для телефона.

<a id="dec26-sources"></a>

## 26 декабря 2026 года · Остановка программы страницы

| ПК, экран 1920 × 1080 | Телефон, экран 480 × 1040 |
|---|---|
| ![Точка останова в боковой панели](media/orbita-dec26-desktop-browser-debug.webp) | ![Выполнение приостановлено под страницей](media/orbita-dec26-phone-browser-debug.webp) |

На обоих снимках синий маркер отмечает четвёртую строку `gauge.js`.
Значение уровня воды ещё не вычислено. После продолжения на странице
появляется 6 м, а сервер получает `GET /reading/6`. Снимки получены
в QEMU TCG через QMP с двух гостевых сборок x86_64 на четырёх vCPU
и 768 МиБ памяти. На ПК использован GOP, в портретном профиле virtio-vga.
Для повтора к `scripts/qemu-web.py --sources` на телефоне добавьте `--phone`.

<a id="dec26-apk-links"></a>

## 26 декабря 2026 года · Android-приложение запрашивает загрузку другого APK

В Links пользователь отменяет переход по первой ссылке, вводит локальный
адрес и разрешает открыть его в браузере. Второй APK сохранён отдельно.
После подтверждения установки на новом рабочем столе появляются оба
ярлыка. Долгое нажатие во втором приложении вызывает сообщение DEX.

| Ссылка до подтверждения | Установка второго APK | После холодного старта | Долгое нажатие в приложении |
| --- | --- | --- | --- |
| [![Адрес и запрашивающий пакет](media/orbita-dec26-69-apk-intent.webp)](media/orbita-dec26-69-apk-intent.webp) | [![Карточка Hello World](media/orbita-dec26-69-apk-second.webp)](media/orbita-dec26-69-apk-second.webp) | [![Оба ярлыка](media/orbita-dec26-69-apk-shortcuts.webp)](media/orbita-dec26-69-apk-shortcuts.webp) | [![Копирование в буфер приложения](media/orbita-dec26-69-apk-dex.webp)](media/orbita-dec26-69-apk-dex.webp) |

[Проверка по касаниям](../scripts/qemu-apk-web.py) с `--links --link-frames`
прошла 26 декабря 2026 года в QEMU x86-64, 2 vCPU, образ телефона 69b,
программный рендеринг и virtio-2d, 480×1040 при масштабе 100%.
У второго запуска нет сетевого устройства. Оригинальный выпуск
[Hello World Self-Aware 1.1.0](apk-release.md) сверён на хосте по подписи
и SHA-256. Проверены сохранённые байты двух APK на временном диске.
[Данные 30 захватов QMP](apk-links.md#измерение-движения) описывают
движение карточки под нагрузкой эмулятора.

### Переход из запущенного APK к загрузке через TLS 1.3

| Явное разрешение в Links | Браузер перед сохранением |
| --- | --- |
| [![Проверенный адрес](media/orbita-dec26-69-apk-tls.webp)](media/orbita-dec26-69-apk-tls.webp) | [![Предложение загрузки](media/orbita-dec26-69-apk-tls-offer.webp)](media/orbita-dec26-69-apk-tls-offer.webp) |

QEMU x86-64, 2 vCPU, отдельный тестовый образ телефона 69b, virtio-2d
с программной отрисовкой, 480×1040, масштаб 100%.
[Тест](apk-links.md#загрузка-в-госте-через-tls-13) проверяет трафик
с одноразовым CA на loopback хоста. После установки второй APK
запускается в госте без сети.

### Что мешает установке двух магазинов Android

| Droid-ify 0.7.9 | Neo Store 1.3.3 |
| --- | --- |
| [![Карточка Droid-ify](media/orbita-dec26-69-apk-droidify.webp)](media/orbita-dec26-69-apk-droidify.webp) | [![Карточка Neo Store](media/orbita-dec26-69-apk-neostore.webp)](media/orbita-dec26-69-apk-neostore.webp) |

В двух [сценариях QEMU](apk-stores.md#тест-в-orbita-phone)
на телефоне 69c с временными дисками браузер загрузил оригиналы APK с
локального HTTP-сервера. Установщик распознал требования к нативным
библиотекам и заблокировал установку. Подписи на этом этапе сверялись
на хосте. Приложения не запускались. 26 декабря 2026 года, x86-64,
2 vCPU, программная отрисовка, virtio-2d, 480×1040, масштаб 100%.

<a id="dec26-network"></a>

## 26 декабря 2026 года · Сеть в инструментах разработчика

| ПК, экран 1920 × 1080 | Телефон, экран 480 × 1040 |
|---|---|
| ![Журнал рядом с сайтом](media/orbita-dec26-desktop-browser-network.webp) | ![Журнал под страницей](media/orbita-dec26-phone-browser-network.webp) |

Снимки получены через QMP с двух гостевых сборок x86_64 в QEMU TCG
на четырёх vCPU с 768 МиБ памяти. На ПК использован GOP, в портретном
профиле virtio-vga. Команда `scripts/qemu-web.py --journal` запускает
локальный HTTP-сервер. В телефоне добавлен флаг `--phone`. Прогноз ветра
на странице приходит из JSON, запрос приливов получает предусмотренный
сценарием ответ 404. В панели видны четыре обращения гостевого браузера.

<a id="vm-compute"></a>

## 24 декабря 2026 года · Интерфейс ПК и телефона через Vulkan в Orbita VM

| Телефон | Переход в браузер | Центр управления |
| --- | --- | --- |
| [![Домашний экран](media/orbita-dec24-68-vm-phone.webp)](media/orbita-dec24-68-vm-phone.webp) | [![Новая вкладка](media/orbita-dec24-68-vm-browser.webp)](media/orbita-dec24-68-vm-browser.webp) | [![Регуляторы звука и яркости](media/orbita-dec24-68-vm-controls.webp)](media/orbita-dec24-68-vm-controls.webp) |

[![Растягивание рабочего стола до 1217×723](media/orbita-dec24-68-vm-edge.webp)](media/orbita-dec24-68-vm-edge.webp)

[Оконная проверка](../scripts/vm-window.py) в Xvfb и xfwm4 на Linux,
масштаб 100 %, программный x86-64 и Mesa lavapipe. У телефона размер
содержимого 480×1040. В этом запуске батарея и SIM не подключались.
У рабочего стола после перетаскивания края ширина 1217 пикселей, шаг
строки Vulkan 5120 байт. Захваченные кадры окна сохранены без изменения
RGB. Хост принял четыре слоя начального рабочего стола и два слоя
телефона. Ядро подтвердило `vm-vulkan` в обоих запусках.

<a id="direct-vm-modes"></a>

## 24 декабря 2026 года · Заголовок и разрешение Orbita VM

| Исходное окно 1288×840 | Наведение на закрытие |
| --- | --- |
| [![Рабочий стол 1280×800](media/orbita-dec24-67-vm-native.webp)](media/orbita-dec24-67-vm-native.webp) | [![Подсветка закрытия](media/orbita-dec24-67-vm-hover.webp)](media/orbita-dec24-67-vm-hover.webp) |
| [![Развёрнуто, гость 1920×1044](media/orbita-dec24-67-vm-maximized.webp)](media/orbita-dec24-67-vm-maximized.webp) | [![Полный экран 1920×1080](media/orbita-dec24-67-vm-fullscreen.webp)](media/orbita-dec24-67-vm-fullscreen.webp) |

[Перетаскивание за угол](media/orbita-dec24-67-vm-corner.webp) уменьшило
клиентскую область до 1190×723. В тесте проверены сообщение ядра, размеры
новой текстуры и надпись в заголовке. В полном экране отрисовывается
только рабочий стол. В [сценарии X11](../scripts/vm-window.py) на Linux
использованы Xvfb, xfwm4, программный x86-64 и wgpu/Vulkan на Mesa
lavapipe, монитор 1920×1080, масштаб 100 %. Снимки окна в WebP
совпадают с RGB оригиналов. Быстродействие физического GPU не измерялось.

## 24 декабря 2026 года · Настройка скорости видео

[![Меню со скоростью 1,25× и сохранением высоты звука](media/orbita-dec24-67k-video-pitch.webp)](media/orbita-dec24-67k-video-pitch.webp)

Кадр гостя ПК в QEMU с разрешением 1920×1080. [Проверка видеоплеера](../scripts/qemu-media.py)
нажала `S` и `End` после выбора скорости 1,25×. Подпись последнего
пункта остаётся на месте при переключении галочки. Файл WebP без потерь
совпадает с исходным снимком по каждому пикселю.

## 24 декабря 2026 года · Загрузка сайта и диагностика DNS

### Браузер и сеть в QEMU

| До исправления | После исправления |
| --- | --- |
| [![Потеря пакета прерывает загрузку](media/orbita-dec24-dns-before.webp)](media/orbita-dec24-dns-before.webp) | [![Сайт lake.test после повтора и DNS по TCP](media/orbita-dec24-dns-after.webp)](media/orbita-dec24-dns-after.webp) |
| [![Без адаптера сообщалось об отсутствии DNS](media/orbita-dec24-dns-no-nic-before.webp)](media/orbita-dec24-dns-no-nic-before.webp) | [![Браузер обнаружил отсутствие сетевой карты](media/orbita-dec24-dns-no-nic-after.webp)](media/orbita-dec24-dns-no-nic-after.webp) |

В первой строке [тот же сценарий](browser-dns.md) с потерей первого
UDP-пакета, сменой регистра, CNAME, отказом EDNS и ответом по TCP.
После исправления гость загрузил страницу, выполнил скрипт и отправил
запрос по нажатию на «Save walk». Во второй строке сетевая карта
отключена при запуске. Снимки сделаны через QMP при 1920×1080.
Сравнение WebP с исходными PPM дало ноль отличающихся пикселей.

В [телефонном режиме](media/orbita-dec24-dns-phone.webp) та же страница
загрузилась по имени через адресную строку. В журнале HTTP подтверждены
обращения к странице, обработчику загрузки и обработчику кнопки.

### Видео Plyr поверх страницы

| ПК · UEFI GOP 1920×1080 | Телефон · virtio-2d 480×1040 |
| --- | --- |
| [![Мини-плеер в окне](media/orbita-dec24-67-pip-pc.webp)](media/orbita-dec24-67-pip-pc.webp) | [<img src="media/orbita-dec24-67-pip-phone.webp" width="216" alt="Мини-плеер над адресной строкой">](media/orbita-dec24-67-pip-phone.webp) |

Снимки гостей x86-64 в QEMU TCG, программный рендер, масштаб 100%.
[Проверка Plyr](../scripts/qemu-web-player.py) с ключом `--pip`
на локальной странице проверила выход контрольного кадра за исходную
область и возврат по Esc. На телефоне после включения звука датчик
повернул экран в 1040×480. Кадры 6 и 11 совпали с эталоном в пределах
допуска, последний кадр сохранился при возврате в портретный режим.
Оба WebP сохранены без потерь, отличие от исходных PPM равно нулю.

## 24 декабря 2026 года · Положение кнопок, иконки и управление связью

### Управление развёрнутым окном

| Дублирование до исправления | Один набор в верхней панели |
| --- | --- |
| [![Две группы кнопок](media/orbita-dec24-67-controls-before-max.webp)](media/orbita-dec24-67-controls-before-max.webp) | [![Одна группа кнопок](media/orbita-dec24-67-controls-after-dark-max.webp)](media/orbita-dec24-67-controls-after-dark-max.webp) |
| [![Наведение на закрытие](media/orbita-dec24-67-controls-after-light-hover.webp)](media/orbita-dec24-67-controls-after-light-hover.webp) | [![Панель внизу](media/orbita-dec24-67-controls-after-dark-bottom.webp)](media/orbita-dec24-67-controls-after-dark-bottom.webp) |

Внизу слева подсветка кнопки закрытия в светлой теме. Справа кнопки
остаются в окне при нижней панели. Все четыре изображения получены
на хосте через штатный `SoftRenderer` из
[примера](../crates/orbita-ui/examples/window_controls.rs) при 1280×800
и масштабе 100 %. Сравнение исходных PNG и WebP дало 0 отличающихся
пикселей. Правила размещения и переходов описаны в
[настройках оболочки](shell-design.md).

### Иконки телефона в двух темах

| Тёмная | Тёмная прозрачная | Светлая | Светлая прозрачная |
| --- | --- | --- | --- |
| [![Тёмный экран](media/orbita-dec24-67-dark-phone.webp)](media/orbita-dec24-67-dark-phone.webp) | [![Прозрачные иконки](media/orbita-dec24-67-dark-phone-clear.webp)](media/orbita-dec24-67-dark-phone-clear.webp) | [![Светлый экран](media/orbita-dec24-67-light-phone.webp)](media/orbita-dec24-67-light-phone.webp) | [![Светлые прозрачные иконки](media/orbita-dec24-67-light-phone-clear.webp)](media/orbita-dec24-67-light-phone-clear.webp) |

[Пример appearance](../crates/orbita-ui/examples/appearance.rs) отрисовал
тот же интерфейс на хосте через `SoftRenderer` при 480×1040 и масштабе 100%.
Входные данные одинаковы, профили модема и аккумулятора отключены.
Сохранено без потерь, сравнение WebP с PNG дало ноль расхождений.

### Переключатель авиарежима

| Сеть 4G | Авиарежим |
| --- | --- |
| [![Зарегистрирован модем](media/orbita-dec24-67-arm-devices.webp)](media/orbita-dec24-67-arm-devices.webp) | [![Отключена радиосвязь](media/orbita-dec24-67-arm-flight.webp)](media/orbita-dec24-67-arm-flight.webp) |

Оба кадра получены через QMP при проверке модема в QEMU ARM64 на
образе 66d. Разрешение VirtIO GPU 480×1040, масштаб 100 %, 384 МиБ
оперативной памяти, один vCPU. WebP сохранены без потери пикселей.

| Телефон повёрнут вправо | Авиарежим включён |
| --- | --- |
| [![Связь 4G в альбомном режиме](media/orbita-dec24-67-side-controls.webp)](media/orbita-dec24-67-side-controls.webp) | [![Авиарежим после поворота](media/orbita-dec24-67-side-flight.webp)](media/orbita-dec24-67-side-flight.webp) |

Вторая пара снята в QEMU ARM64 на том же образе с двумя vCPU.
Поворот в положение 1040×480 задан через виртуальный датчик.
Здесь пиксели QMP развернуты в ориентацию пользователя при масштабе
100 %. После обратного поворота RGB совпадает с исходным по байтам.

## 24 декабря 2026 года · Передача файла в приложение

### Передача PNG с телефона в открытое Android-приложение

В Проводнике удерживаем `Glacier.png` и выбираем Inspector.
Оболочка запрашивает согласие перед выдачей копии. Окно получателя
показывает результат проверки первых четырёх байт, длину и MIME.

| Выбор приложения | Разрешение на копию | Результат DEX |
| --- | --- | --- |
| [![Получатель](media/orbita-dec24-67-arm-recipient.webp)](media/orbita-dec24-67-arm-recipient.webp) | [![Подтверждение](media/orbita-dec24-67-arm-consent.webp)](media/orbita-dec24-67-arm-consent.webp) | [![Префикс PNG](media/orbita-dec24-67-arm-received.webp)](media/orbita-dec24-67-arm-received.webp) |

Три кадра QMP 480×1040 из ARM64-гостя с временным диском.
[Сценарий с OCR](../scripts/qemu-arm-share.py) использует
[Inspector из проекта](../crates/orbita-apk/tests/inspector/InspectorActivity.java).
[Доступ к каталогу остаётся закрытым](apk-drop.md#выбор-на-телефоне-и-пк).

### Перетащить PNG в работающее Android-приложение

В гостевой Orbita на x86-64 сначала открыты «Файлы» и Inspector.
Удержание подсвечивает область приёма. Отпускание открывает запрос.
После отмены приложение по-прежнему ожидает файл. Только повторная
передача с подтверждением возвращает в DEX тип, размер и префикс PNG.

[![Граница области приёма и файл под указателем](media/orbita-dec24-66-android-hover.webp)](media/orbita-dec24-66-android-hover.webp)
[![Проверка имени, типа, размера и получателя](media/orbita-dec24-66-android-approval.webp)](media/orbita-dec24-66-android-approval.webp)
[![Ответ Inspector после явного разрешения](media/orbita-dec24-66-android-received.webp)](media/orbita-dec24-66-android-received.webp)

Все три снимка получены через QMP с программной отрисовкой GOP
1920×1080. Тест использует временный диск, APK из исходников проекта
и штатные обои `Glacier.png`, без сетевого устройства. См.
[ограничения передачи](apk-drop.md) и [проверку](../scripts/qemu-android-drop.py).

<a id="native-vm-window"></a>

## 24 декабря 2026 года · Рабочий стол в собственном окне Orbita VM

| Рабочий стол | Терминал после `Ctrl+Alt+T` |
| --- | --- |
| [![Рабочий стол](media/native-vm-desktop.webp)](media/native-vm-desktop.webp) | [![Ответ на echo ok](media/native-vm-terminal.webp)](media/native-vm-terminal.webp) |

Оба снимка окна сделаны на X11 с нативным размером 1280×800.
В гостевую OS переданы нажатия клавиш и ввод `echo ok`. Здесь
использовались программный процессор и Vulkan llvmpipe.

<a id="native-vm-first"></a>

## 24 декабря 2026 года · Первая отрисовка в Orbita VM

![Заставка с логотипом Orbita в госте 800×600](media/orbita-vm-native-first.webp)

Снимок `--frame` [прямого запуска](vm.md) получен чтением текстуры Vulkan.
Сохранён в WebP без потерь, сравнение с PPM дало 0 отличающихся пикселей.

## 24 декабря 2026 года · Поиск, приложения и файлы

<a id="dec24-phone-search"></a>

### Как найти браузер на телефоне

| Открытие поиска | Ввод `brow` | Запуск из списка |
| --- | --- | --- |
| ![Список приложений и клавиатура](media/qemu-phone-search-open.webp) | ![Браузер по английскому запросу](media/qemu-phone-search-browser.webp) | ![Новая вкладка браузера](media/qemu-phone-search-launched.webp) |

Кадры сняты в QEMU x86-64 при 480×1040. [Сценарий](../scripts/qemu-mobile.py)
с ключом `--find` открывает поиск, вводит текст через экранную клавиатуру,
очищает поле, закрывает панель и запускает браузер после повторного
ввода. Окно сравнивается с запуском по значку на рабочем столе.
Поиск сопоставляет имена приложений и их ключи. Все три WebP сохранены
без потерь и сверены с исходными кадрами по пикселям.

<a id="dec24-audio-queue"></a>

### Аудиоплеер и очередь

| Запись с обложкой | Очередь | Перенос дорожки |
| --- | --- | --- |
| ![Плеер с подсветкой](media/qemu-phone-audio-playing.webp) | ![Семь записей](media/qemu-phone-audio-queue-ready.webp) | ![Текущая запись на второй строке](media/qemu-phone-audio-queue-moved.webp) |

| Режим правки | После удаления | Переход к Opus |
| --- | --- | --- |
| ![Кнопки удаления](media/qemu-phone-audio-queue-edit.webp) | ![Осталось шесть записей](media/qemu-phone-audio-queue-removed.webp) | ![Следующая дорожка](media/qemu-phone-audio-queue-next.webp) |

[Сценарий для телефона](../scripts/qemu-audio.py) с параметрами
`--phone --cover --flac --edit-queue` запущен в QEMU TCG x86-64
на дисплее VirtIO VGA 480×1040. Сравнение кадров проверяет перенос
и возврат записи, отключение автоперехода и удаление из очереди.
В потоке AC97 обнаружено 511 интервалов с тестовым сигналом MP3,
ноль на паузе, 532 после продолжения из медиатеки и 526 после
перехода к Opus.

<a id="dec24-web-components"></a>

### Веб-компоненты и медиапоток

[Тестовая страница с LitElement](../scripts/qemu-web.py) работает
в настольном и мобильном браузере. Переключение единиц и времени суток
меняет цвет, текст и элементы формы на месте.

| Днём | Вечером | Первый кадр WebM | Последний кадр |
| --- | --- | --- | --- |
| ![Прогноз и единицы](media/qemu-phone-web-day-c.webp) | ![Переключение после касания](media/qemu-phone-web-dusk-f.webp) | ![Первый кадр до последней части](media/qemu-phone-player-buffering.webp) | ![Конец ролика после поворота](media/qemu-phone-player-restored.webp) |

| Браузер на рабочем столе | Прокрутка видео после поворота |
| --- | --- |
| ![Веб-компонент на ПК](media/qemu-desktop-web-day-c.webp) | ![Телефон в альбомной ориентации](media/qemu-phone-player-seek-logical.webp) |

Локальный HTTP-сервер отдал модуль и четыре зависимости. Проверены
изолированные стили, ввод с экранной клавиатуры и заголовки запросов.
В тесте MSE с Plyr первый кадр появился до последнего запроса данных.
Для кадров 0, 6 и 11 средняя абсолютная ошибка канала RGB относительно
FFmpeg составила 1,5, 1,5 и 1,4 из 255. AC97 подтвердил 43 интервала по
20 мс. На поворот в 1040×480 и обратно плеер ответил без сброса позиции.

<a id="dec24-android-layout-events"></a>

### Передача данных между экранами Android и управление касанием

Кадры QMP сняты в Orbita Phone при 480×1040. Снимок слева в верхнем
ряду получен в QEMU x86-64 на сборке 64a. Остальные кадры получены в
QEMU virt с двумя Cortex-A72, 384 МиБ и VirtIO GPU. WebP без потерь
сверены по каждому каналу RGB с исходными PPM.

| Удержание, x86-64 | Заметка после перезапуска, ARM64 | Второй экран, ARM64 |
|---|---|---|
| [![Сообщение внутри исходного APK](media/orbita-dec24-65-apk-x86.webp)](media/orbita-dec24-65-apk-x86.webp) | [![Данные из двух DEX](media/orbita-dec24-65-apk-note.webp)](media/orbita-dec24-65-apk-note.webp) | [![Текст через Intent](media/orbita-dec24-65-apk-extras.webp)](media/orbita-dec24-65-apk-extras.webp) |

[Hello World Self-Aware](apk-release.md) 1.1.0 и [Jot](apk-multidex.md)
на сборке 64a загружены через браузер и открыты повторно после
перезапуска без сети. В первом случае использован APK из выпуска,
во втором код двух экранов собственной заметки разделён между двумя
DEX. На сборке 65p кнопка из XML [Intent Extras Demo](apk-execution.md)
передаёт строку второй Activity. Проверены возврат и повторный переход.

| Группа вариантов | Переключатель | Ползунок и число |
|---|---|---|
| [![В группе выбран Paper](media/orbita-dec24-65-apk-radio.webp)](media/orbita-dec24-65-apk-radio.webp) | [![Включённый ToggleButton](media/orbita-dec24-65-apk-toggle.webp)](media/orbita-dec24-65-apk-toggle.webp) | [![Ползунок достиг 50](media/orbita-dec24-65-apk-seek.webp)](media/orbita-dec24-65-apk-seek.webp) |

Для [приложений CommonsWare](apk-controls.md) взяты исходные Java и XML
из зафиксированной версии. Каждый пакет протестирован в госте с чистым
томом без сетевой карты. RadioButton и ToggleButton проверены на 64a,
SeekBar на 65p. Эти сборки не включены в дистрибутив.

<a id="dec24-modules"></a>

## 24 декабря 2026 года · Программы и мультимедиа телефона

### Горячая замена и прерывание жеста на ARM64

Гость `virt` в QEMU, программная отрисовка, VirtIO GPU, 480×1040,
масштаб 1. В первой проверке [сценарий редактора](../scripts/qemu-modules.py)
с параметрами `--arm --editor-actions` открывает пример из настроек,
запускает наблюдение за исходным кодом сочетанием Ctrl+Shift+Enter,
заменяет 32 на 35 и сохраняет. После ошибки сборки исходный текст
на диске содержит лишнюю букву, а последний рабочий модуль (107 байт)
сохранился. И до, и после холодного запуска команда `module eval thermo 20`
записала в файл `71 °F`.

| Редактор и действия | Ошибка при сборке | После перезапуска |
|---|---|---|
| [![Редактор](media/orbita-dec24-64-wat-editor.webp)](media/orbita-dec24-64-wat-editor.webp) | [![Ошибка сборки](media/orbita-dec24-64-wat-invalid.webp)](media/orbita-dec24-64-wat-invalid.webp) | [![Результат](media/orbita-dec24-64-wat-restored.webp)](media/orbita-dec24-64-wat-restored.webp) |

<a id="dec24-arm64-ring"></a>

Во второй проверке два виртуальных ядра и 384 МиБ памяти.
[Сценарий телефона](../scripts/qemu-arm-phone.py) с `--ring-during-pull`
удерживает палец посередине экрана при открытии Центра управления.
Виртуальный модем сообщает о входящем вызове. Оболочка прекращает
жест и игнорирует отпускание над кнопкой ответа. Сценарий сверяет
журнал команд модема. Только отдельное касание отвечает на звонок.
Проверено управление вызовами, голосового канала у стенда нет.

| Панель в движении | Входящий вызов | Ответ |
|---|---|---|
| [![Потянуть](media/orbita-dec24-64-ring-ring-pull.webp)](media/orbita-dec24-64-ring-ring-pull.webp) | [![Входящий](media/orbita-dec24-64-ring-interrupted.webp)](media/orbita-dec24-64-ring-interrupted.webp) | [![Ответ](media/orbita-dec24-64-ring-answer.webp)](media/orbita-dec24-64-ring-answer.webp) |

### Сборка модуля в редакторе

На телефоне x86-64 в QEMU [компилятор WAT](modules.md) работает в гостевой
ОС. Сценарий меняет константу в исходном коде, сохраняет и вносит ошибку.
При входе после перезагрузки выполняется последний корректный двоичный
файл. Редактор на этих кадрах ещё без новой панели действий.

| Первый вызов | После правки | Ошибка в тексте | Повторный вход |
|---|---|---|---|
| [![Первый вызов](media/orbita-dec24-64-module-compiled.webp)](media/orbita-dec24-64-module-compiled.webp) | [![После правки](media/orbita-dec24-64-module-published.webp)](media/orbita-dec24-64-module-published.webp) | [![Ошибка в тексте](media/orbita-dec24-64-module-invalid.webp)](media/orbita-dec24-64-module-invalid.webp) | [![Повторный вход](media/orbita-dec24-64-module-restored.webp)](media/orbita-dec24-64-module-restored.webp) |

Тот же [сценарий](../scripts/qemu-modules.py) на одном виртуальном
ядре AArch64. Файлы `thermo.wat` и `thermo.wasm` проверены независимо,
включая чтение после холодного старта. Для запуска использовался
`module eval thermo 20` с перенаправлением в обычный файл.

| 68 °F | Код в редакторе | 71 °F после ошибки | 71 °F после перезапуска |
|---|---|---|---|
| [![68 °F](media/orbita-dec24-64-arm-module-compiled.webp)](media/orbita-dec24-64-arm-module-compiled.webp) | [![Код в редакторе](media/orbita-dec24-64-arm-module-published.webp)](media/orbita-dec24-64-arm-module-published.webp) | [![71 °F после ошибки](media/orbita-dec24-64-arm-module-last-good.webp)](media/orbita-dec24-64-arm-module-last-good.webp) | [![71 °F после перезапуска](media/orbita-dec24-64-arm-module-restored.webp)](media/orbita-dec24-64-arm-module-restored.webp) |

<a id="dec24-media-range"></a>

### Браузер, кэш изображений и загрузка видео по частям

QEMU x86-64 UEFI, программная отрисовка, масштаб 1.
Портретные кадры 480×1040. В альбомном режиме изображение повёрнуто на
90° в координаты экрана 1040×480. На странице [Field notes в первой вкладке](media/orbita-dec24-64-web-web-catalog-1.webp)
девять операций
декодирования в каждой вкладке привели к пяти запросам SVG. Между
вкладками данные не переиспользовались. Сервер с локальным адресом
через e1000 моделирует промежуточный кэш с возрастом ответа 30 секунд.

В тесте Plyr 3.8.3 первый кадр H.264 виден после ответа HTTP 206 на
`Range: bytes=0-53496`. Для второй части страница получает
`Range: bytes=53497-`, принимает данные через `response.body` и
передаёт их в MediaSource. Кадры 0, 6 и 11 проверены по FFmpeg.
Ролик с тестовой таблицей 96×64 и двумя секундами AAC-LC запускается
после касания. Видеоплеер работает с загрузкой по HTTP на локальном
стенде. Публичные сервисы в этом сценарии не проверяются.

| Каталог во второй вкладке | Первый кадр до второго запроса | Завершение |
|---|---|---|
| [![Вторая вкладка каталога](media/orbita-dec24-64-web-web-catalog-2.webp)](media/orbita-dec24-64-web-web-catalog-2.webp) | [![Первая часть](media/orbita-dec24-64-web-player-buffering.webp)](media/orbita-dec24-64-web-player-buffering.webp) | [![Воспроизведение завершилось](media/orbita-dec24-64-web-player-restored.webp)](media/orbita-dec24-64-web-player-restored.webp) |

[![Перемотка к середине после поворота](media/orbita-dec24-64-web-player-seek-logical.webp)](media/orbita-dec24-64-web-player-seek-logical.webp)

<a id="dec24-arm64-android-shortcuts"></a>

### Кэш изображений и просмотр видео на ПК

Стенд UEFI x86‑64 с программной отрисовкой, GOP 1920×1080,
масштаб 1. Для сравнения с телефоном из кадров QMP вырезана область
948×648 в точке (460, 200). В двух вкладках одинаковые изображения
были показаны 18 раз, сервер получил 10 запросов. Локальная
страница с Plyr показывает первый кадр до запроса второй части
ролика. [Тест проигрывания](../scripts/qemu-web-player.py) проверяет
также звук, переход по шкале и сохранение закладки.

![Вторая вкладка каталога](media/orbita-dec24-64-pc-web-catalog-2.webp)
![Первый кадр при загрузке следующей части](media/orbita-dec24-64-pc-player-buffering.webp)
![Просмотр после перемотки](media/orbita-dec24-64-pc-player-seek.webp)

### Ярлыки Android, заметки и выбор из списка на телефоне

Кадры QMP получены на Orbita Phone ARM64 в QEMU virt, TCG, два Cortex-A72,
384 МиБ ОЗУ и VirtIO 480×1040. Каждый WebP без потерь сверен с исходным
PPM по всем каналам RGB.

| Ярлык из APK | Перед открытием | Предпросмотр заметки | После перезагрузки |
|---|---|---|---|
| [![Иконка исходного APK](media/orbita-dec24-64-apk-home.webp)](media/orbita-dec24-64-apk-home.webp) | [![Подтверждение](media/orbita-dec24-64-apk-home-review.webp)](media/orbita-dec24-64-apk-home-review.webp) | [![Второй экран](media/orbita-dec24-64-apk-jot-preview.webp)](media/orbita-dec24-64-apk-jot-preview.webp) | [![Заметка после холодного старта](media/orbita-dec24-64-apk-jot-restored.webp)](media/orbita-dec24-64-apk-jot-restored.webp) |

Для [опубликованного Hello World Self-Aware](apk-release.md) 1.1.0
сборка 64p показала исходный PNG и метку APK после холодного запуска
без сети. Карточка потребовала отдельного подтверждения. В
[приложении Jot](apk-state.md) на сборке 63a строка `12 345` прошла
через экранную клавиатуру, приватную Activity и сохранение в
`SharedPreferences`. Записка восстановлена после перезагрузки.

| Подсказка после трёх букв | Выбор в меню | Две отметки | Сетка |
|---|---|---|---|
| [![Подсказка lorem](media/orbita-dec24-64-apk-suggestion.webp)](media/orbita-dec24-64-apk-suggestion.webp) | [![Выбрано ipsum](media/orbita-dec24-64-apk-spinner.webp)](media/orbita-dec24-64-apk-spinner.webp) | [![Выбраны две строки](media/orbita-dec24-64-apk-checklist.webp)](media/orbita-dec24-64-apk-checklist.webp) | [![Нажата ячейка amet](media/orbita-dec24-64-apk-grid.webp)](media/orbita-dec24-64-apk-grid.webp) |

Четыре приложения [CommonsWare Selection](apk-controls.md) собраны из
неизменённых Java-файлов, разметок и ресурсов зафиксированной ревизии.
В [проверке](../scripts/qemu-apk-adapters.py) сборки 64p каждый APK получил
отдельный чистый том без сетевой карты. Заголовки обновляют обработчики
из DEX. Приложения собраны специально для проверки и не входят в образ.
Эти результаты охватывают лишь часть Android API.

<a id="dec24-codecs"></a>

### AV1 и VP9 в плеере ARM64

В [сценарии плеера](../scripts/qemu-arm-video.py) 384 МиБ ОЗУ,
одно виртуальное ядро для AV1 и два для VP9. В каждом режиме проверялись
[контейнеры MP4 и WebM](webm.md). Эталонную таблицу 96×64 декодировали
встроенным плеером и FFmpeg. Сравнивались RGB экспортированных оригиналов
в позициях 0 и 6, до увеличения изображения на экране. Число интервалов
указывает на вывод в VirtIO Sound и зависит от момента остановки.
Во всех четырёх прогонах пауза прекратила вывод сигнала.

| Видео | Контейнер | Звук | CRC кадра 0 | CRC кадра 6 | Интервалы PCM |
|---|---|---|---|---|---|
| AV1 | MP4 | AAC-LC | `27eacbbe` | `6a256ed0` | 8 |
| AV1 | WebM | Opus | `27eacbbe` | `6a256ed0` | 15 |
| VP9 | MP4 | AAC-LC | `cabef0f1` | `8198c6f9` | 18 |
| VP9 | WebM | Opus | `cabef0f1` | `8198c6f9` | 29 |

| AV1, первый кадр | AV1, перемотка | VP9, воспроизведение |
|---|---|---|
| [![AV1, первый кадр](media/orbita-dec24-64-av1-start.webp)](media/orbita-dec24-64-av1-start.webp) | [![AV1, перемотка](media/orbita-dec24-64-av1-seek.webp)](media/orbita-dec24-64-av1-seek.webp) | [![VP9, воспроизведение](media/orbita-dec24-64-vp9-webm.webp)](media/orbita-dec24-64-vp9-webm.webp) |

<a id="dec24-install"></a>

## 24 декабря 2026 года · От загрузки до запуска

<a id="dec24-63-lens"></a>

### Значки, стекло и цвет обоев

Домашний экран в гостевой Orbita Phone x86-64. [Сценарий](../scripts/qemu-personalize.py)
открывает оформление удержанием, включает режим «Стекло» и ведёт
ползунок от «Авто» к «Тёмным». Белый круг в третьем кадре показывает
место касания. Пипетка временно убирает сетку с экрана.

| До изменения | Чистое стекло | Перетягивание | Цвет с обоев |
|---|---|---|---|
| [![Тёмная тема](media/orbita-dec24-63-lens-home.webp)](media/orbita-dec24-63-lens-home.webp) | [![Прозрачные значки](media/orbita-dec24-63-lens-glass.webp)](media/orbita-dec24-63-lens-glass.webp) | [![Между режимами](media/orbita-dec24-63-lens-tone-contact.webp)](media/orbita-dec24-63-lens-tone-contact.webp) | [![Образец с увеличением](media/orbita-dec24-63-lens-loupe.webp)](media/orbita-dec24-63-lens-loupe.webp) |

Вторая часть проверки меняет тон на 311°, насыщенность на 71%,
стекло на 68% и масштаб на 86%. Виртуальная машина загружается
заново с тем же томом. Скрытые подписи и расположение значков
восстанавливаются. Кнопка `Aa` вновь показывает имена.

| Выбранный цвет | Холодный старт | После нажатия `Aa` |
|---|---|---|
| [![Без подписей](media/orbita-dec24-63-lens-selected.webp)](media/orbita-dec24-63-lens-selected.webp) | [![Цвет сохранился](media/orbita-dec24-63-lens-reboot.webp)](media/orbita-dec24-63-lens-reboot.webp) | [![Подписи восстановлены](media/orbita-dec24-63-lens-captions.webp)](media/orbita-dec24-63-lens-captions.webp) |

<a id="dec24-arm64-android-apps"></a>

### Установка APK, сохранение выбора и прокрутка на ARM64

Кадры QMP получены на Orbita Phone ARM64 в QEMU virt, TCG, два Cortex-A72,
384 МиБ ОЗУ и экран VirtIO 480×1040. Файлы WebP без потерь сверены по
каждому каналу RGB с исходными PPM. На первом кадре браузер уже записал
файл под локальным именем и предлагает открыть карточку приложения.
Для установки и запуска нужны два отдельных подтверждения.

| Загрузка через браузер | Выбор остановки | После перезагрузки | Сторонний список |
|---|---|---|---|
| [![Сохранённый APK](media/orbita-dec24-63-apk-download.webp)](media/orbita-dec24-63-apk-download.webp) | [![Маршрут. Выбор Marina](media/orbita-dec24-63-apk-transit.webp)](media/orbita-dec24-63-apk-transit.webp) | [![Восстановленный заголовок](media/orbita-dec24-63-apk-restored.webp)](media/orbita-dec24-63-apk-restored.webp) | [![Последний пункт ListViewDemo](media/orbita-dec24-63-apk-commons.webp)](media/orbita-dec24-63-apk-commons.webp) |

В [сценарии загрузки](../scripts/qemu-apk-web.py) локальный HTTP-сервер отдал
[Transit.apk](apk-state.md). Код DEX сохранил выбор «№ 1 · Marina».
После холодного старта без сети приложение прочитало его из SharedPreferences.
Второй [сценарий](../scripts/qemu-apk-commons.py) использует неизменённые
[исходники CommonsWare](apk-list.md) под Apache License 2.0. При прокрутке
заголовок сохранил `lorem`. Касание последней строки заменило его на `purus`.
Для этой проверки APK собран из исходников на хосте и выполнен только в госте.

| Перед установкой Transit | Готовый APK после установки из браузера |
| --- | --- |
| ![Идентификатор, версия и права](media/orbita-dec24-63-apk-install.webp) | ![Hello World Self-Aware и локальное сообщение приложения](media/orbita-dec24-63-apk-web-release.webp) |

В отдельном проходе с `--release` использован готовый APK Hello World
Self-Aware 1.1.0. На хосте до проверки сверены SHA-256 и подписи v1/v2.
Внутри гостя подпись не проверяется. Браузер скачал пакет через локальный
HTTP-сервер. После установки виртуальная машина загружена без сетевого
адаптера. Проверены байты APK, запуск кода DEX и обработка удержания.
Текст «copied clipboard» пришёл от приложения. Буфер в этом опыте
локален для приложения.

<a id="dec24-63-web"></a>

### Браузер на ПК и телефоне

Одна страница Northline загружена с локального сервера по HTTP через e1000.
При нажатии на кнопку шаблон lit-html 3.3.3 обновляет фон SVG, текст
и доступное действие. В компактном окне ПК страница использует
`@media (max-height: 600px)`. [Сценарий](../scripts/qemu-web.py) сравнивает
также журнал запросов к ресурсам.

| ПК, первая карточка | ПК, Plyr после перемотки |
|---|---|
| [![ПК, первая карточка](media/orbita-dec24-63-web-pc.webp)](media/orbita-dec24-63-web-pc.webp) | [![ПК, Plyr после перемотки](media/orbita-dec24-63-player-pc.webp)](media/orbita-dec24-63-player-pc.webp) |

| Pine Ridge | Shelter Cove | Старт ролика | Конец ролика |
|---|---|---|---|
| [![Pine Ridge](media/orbita-dec24-63-web-ridge.webp)](media/orbita-dec24-63-web-ridge.webp) | [![Shelter Cove](media/orbita-dec24-63-web-cove.webp)](media/orbita-dec24-63-web-cove.webp) | [![Старт ролика](media/orbita-dec24-63-player-ready.webp)](media/orbita-dec24-63-player-ready.webp) | [![Конец ролика](media/orbita-dec24-63-player-end.webp)](media/orbita-dec24-63-player-end.webp) |

[Страница с Plyr 3.8.3](browser.md#буферизация-через-mediasource)
подаёт фрагменты H.264 и AAC-LC через два отдельных `SourceBuffer`.
Тестовая таблица 96×64 позволяет проверить номер кадра и время.
При переходе к одной секунде виден кадр 6. На телефоне сохранены
кадры 480×1040 и 1040×480. В альбомном режиме скрипт повернул
вывод QMP на 90° без изменения размеров содержимого.

[![Позиция плеера в альбомном режиме](media/orbita-dec24-63-player-landscape.webp)](media/orbita-dec24-63-player-landscape.webp)

<a id="dec24-63-media"></a>

### Языки субтитров и очередь аудио

На паузе [плеер](video.md#субтитры-и-языки) меняет реплику без изменения
кадра. Для этой строки сохранена только область телефона 600×1024
внутри GOP 1920×1080, начало (660, 28).

| Русский WebVTT | Выбор языка | Английский WebVTT |
|---|---|---|
| [![Русский WebVTT](media/orbita-dec24-63-video-paused.webp)](media/orbita-dec24-63-video-paused.webp) | [![Выбор языка](media/orbita-dec24-63-video-languages.webp)](media/orbita-dec24-63-video-languages.webp) | [![Английский WebVTT](media/orbita-dec24-63-video-english.webp)](media/orbita-dec24-63-video-english.webp) |

При переходе между записями меняются подпись, оформление, формат
и [очередь](audio.md#очередь-воспроизведения). Центр управления
связан с текущим проигрывателем. На этих кадрах размер экрана
виртуальной машины 480×1040, батарея и SIM не подключены.

| MP3 | Следующие записи | Opus | Центр управления |
|---|---|---|---|
| [![MP3](media/orbita-dec24-63-audio-queue-start.webp)](media/orbita-dec24-63-audio-queue-start.webp) | [![Следующие записи](media/orbita-dec24-63-audio-queue.webp)](media/orbita-dec24-63-audio-queue.webp) | [![Opus](media/orbita-dec24-63-audio-queue-next.webp)](media/orbita-dec24-63-audio-queue-next.webp) | [![Центр управления](media/orbita-dec24-63-audio-controls.webp)](media/orbita-dec24-63-audio-controls.webp) |

<a id="dec24-63-vulkan"></a>

### Двойной щелчок и стекло на ПК

Слева двойной щелчок в точке (60, 90) открыл папку «Проекты»
в проводнике на программном рендере. Справа показана сетка после
переключения вида через ползунок. Это кадр вывода QEMU с VirtIO,
Venus и программным Vulkan Mesa. Во время запуска кэш шейдеров
Mesa отключён. Разные разрешения принадлежат двум виртуальным машинам.

| Проводник, 1920×1080 | Vulkan, 1280×800 |
|---|---|
| [![Проводник, 1920×1080](media/orbita-dec24-63-pc-double.webp)](media/orbita-dec24-63-pc-double.webp) | [![Vulkan, 1280×800](media/orbita-dec24-63-vulkan.webp)](media/orbita-dec24-63-vulkan.webp) |

<a id="dec24-handset-devices"></a>

## 24 декабря 2026 года · Устройства, пользователи и приложения

<a id="dec24-icon-positions"></a>

### Размер и подписи на домашнем экране

В меню «Оформление» нажата кнопка `Aa`. После закрытия панели
и перезапуска с тем же диском значки остались по центру своих ячеек.
На экране осталась кнопка поиска. `scripts/qemu-personalize.py`
вернул подписи и повторно прочитал настройки с диска. Цветовой тон
311°, насыщенность 71%, сила стекла 68%, размер 86%. QEMU, x86-64 UEFI,
экран 480×1040, масштаб 1. Кадры QMP сохранены целиком.

| Предпросмотр | После применения | После перезапуска |
| --- | --- | --- |
| ![Кнопка подписей рядом с пипеткой](media/orbita-dec24-62-style-no-names-preview.webp) | ![Домашний экран без подписей](media/orbita-dec24-62-style-selected.webp) | ![Размер и цвет сохранились после загрузки](media/orbita-dec24-62-style-reboot.webp) |

<a id="dec24-browser-sites"></a>

### Браузер на телефоне и ПК

Телефон загружен с отдельным дисплеем VirtIO 480×1040, ПК с экраном
GOP 1920×1080. Обе системы работали в QEMU q35, x86-64 UEFI, TCG,
четыре виртуальных процессора и 768 МиБ памяти. Кадры сохранены целиком
через QMP, без обрезки. У каждого WebP без потерь проверено совпадение
всех пикселей с исходным PPM.

| Начальная страница | Выбор рейса | После нажатия на прогноз | Две открытые вкладки |
| --- | --- | --- | --- |
| ![Поиск и быстрые действия](media/orbita-dec24-62-web-phone-home.webp) | ![Выбран Cedar Island](media/orbita-dec24-62-web-phone-selected.webp) | ![Прилив у Южной пристани](media/orbita-dec24-62-web-phone-flood.webp) | ![Обе вкладки с миниатюрами](media/orbita-dec24-62-web-phone-overview.webp) |

| Расписание на широком экране | Прогноз отлива |
| --- | --- |
| ![Рейсы на ПК](media/orbita-dec24-62-web-desktop-selected.webp) | ![Отлив на второй странице](media/orbita-dec24-62-web-desktop-ebb.webp) |

[Проверка двух страниц](../scripts/qemu-web.py) использует
`--sites --brotli`, на телефоне добавлен `--phone`. Обе страницы
отдаёт локальный HTTP-сервер через эмулируемый e1000.
Расписание использует Bootstrap 5.3.9. Скрипт страницы проверил узкую
и широкую раскладку после перенаправления и загрузки вложенных таблиц
стилей. Выбор Cedar Island изменил страницу. В закладках OrbitaFS
проверен адрес `/routes/cedar`.

Во второй вкладке компонент на Lit HTML 3.3.3 загрузил модуль в Brotli,
зависимость в gzip и двоичный прогноз. После нажатия вместо отлива
0,96 м появился прилив 5,01 м. Возврат через миниатюру восстановил
выбранный рейс без повторной загрузки. Это проверка встроенного браузера
на двух локальных сайтах с настоящими библиотеками.

<a id="dec24-audio-dash"></a>

### Фоновый звук на ARM64

Телефон QEMU `virt`, 384 МиБ, VirtIO GPU 480×1040, масштаб 1,
VirtIO Sound. После сворачивания плеера поток FLAC продолжает звучать.
Приостановка по кнопке в центре управления остановила передачу
исходного сигнала. Проверялись совпадения PCM по 20 мс. Эмулятор
под нагрузкой иногда сбрасывал темп подачи звука, поэтому проверка не
гарантирует непрерывного воспроизведения в реальном времени.

| Плеер | Управление из шторки | Пауза |
| --- | --- | --- |
| ![Воспроизведение FLAC](media/orbita-dec24-62-media-arm-playing.webp) | ![Активная запись](media/orbita-dec24-62-media-arm-control-center.webp) | ![Воспроизведение остановлено](media/orbita-dec24-62-media-arm-center-paused.webp) |

### Управление воспроизведением из медиатеки

Orbita Phone x86-64, QEMU, VirtIO GPU 480×1040, масштаб 1, AC97.
В [проверке аудио](../scripts/qemu-audio.py) нажатие в строке записи
останавливает проигрывание и возобновляет его в том же окне. Найдено
499 интервалов исходного сигнала в плеере, 538 в медиатеке, 0 на паузе,
537 после продолжения. Средняя абсолютная ошибка RGB обложки MP3 по
сравнению с вложением ID3 составила 0,10 в плеере и 0,66 в списке.

| Обложка MP3 | Пауза из списка | После повторного нажатия |
| --- | --- | --- |
| ![Открытый плеер](media/orbita-dec24-62-media-phone-audio-playing.webp) | ![Кнопка запуска в медиатеке](media/orbita-dec24-62-media-phone-audio-list-paused.webp) | ![Индикация воспроизведения](media/orbita-dec24-62-media-phone-audio-list-resumed.webp) |

### Потоковое видео в браузере

В `scripts/qemu-hls.py --dash --progressive` локальный HTTP-сервер
отправляет MPD и отдельные фрагменты H.264 и AAC-LC. Последний ответ
намеренно задержан до показа первого кадра. Проверены запуск, пауза
и переход к другой позиции. На обоих профилях x86-64 средняя абсолютная
ошибка цвета относительно FFmpeg составила 2,4, 2,4 и 2,3 для кадров
0, 6 и 11. На телефоне найдено 44 интервала оригинального сигнала,
на ПК 42. Использованы AC97 и GOP 1920×1080 при масштабе 1. Для телефона
из кадра QMP взята область 600×1024 с началом в (660, 28). Убран только
чёрный фон виртуального монитора. WebP сохранены без потерь.

| До окончания загрузки | После перемотки | Последний кадр |
| --- | --- | --- |
| ![Появился первый кадр](media/orbita-dec24-62-media-dash-hls-buffered.webp) | ![Начало второй секунды](media/orbita-dec24-62-media-dash-hls-seek.webp) | ![Финал клипа](media/orbita-dec24-62-media-dash-hls-played.webp) |

![Воспроизведение того же ролика на рабочем столе](media/orbita-dec24-62-media-pc-hls-seek.webp)

### Поворот экрана и камера

Телефон ARM64, QEMU `virt`, один Cortex-A72, 384 МиБ ОЗУ, VirtIO 2D,
программный вывод 480×1040 с масштабом 1. Одновременно подключены
эмуляторы связи, датчиков и камеры. В двух горизонтальных кадрах
изменена только ориентация исходного снимка QMP.

| Центр управления после поворота | Авиарежим |
| --- | --- |
| ![Горизонтальная шторка](media/orbita-dec24-62t-arm-side-controls.webp) | ![Модем выключен](media/orbita-dec24-62t-arm-side-flight.webp) |

| Домашний экран | Фотосъёмка | Запись клипа | Сохранённые кадры |
| --- | --- | --- | --- |
| ![Главный экран](media/orbita-dec24-62t-arm-camera-home.webp) | ![Камера](media/orbita-dec24-62t-arm-camera-live.webp) | ![Запись](media/orbita-dec24-62t-arm-camera-record.webp) | ![Фото и ролик в медиатеке](media/orbita-dec24-62t-arm-camera-library.webp) |

`scripts/qemu-arm-devices.py` отправил на телефон кадры локального
тестового клипа. После жеста «Домой» Камера прекратила приём кадров.
В AVI сохранены 18 исходных JPEG, ещё на трёх позициях кадр удержан.
Файл проверен через FFmpeg. В медиатеке появились обе миниатюры.
[Инструкции для повтора](arm-phone.md#повторяемые-проверки).

### Вход и запуск приложений

| Экран блокировки ARM64 | Выбор профиля и PIN | Управление пользователями |
| --- | --- | --- |
| ![Экран блокировки ARM64](media/orbita-dec24-arm64-locked.webp) | ![Ввод PIN и выбор пользователя ARM64](media/orbita-dec24-arm64-switch-pin.webp) | ![Настройки двух пользователей ARM64](media/orbita-dec24-arm64-two-users.webp) |

Orbita Phone ARM64 на QEMU `virt` с одним Cortex-A72, 384 МиБ ОЗУ и VirtIO GPU 480×1040. Масштаб интерфейса 1. Снимки сделаны в рамках [проверки входа](accounts.md#вход-на-arm64) с двумя тестовыми профилями. После блокировки временные права root отозваны. Смена профиля открыла рабочий стол пользователя, которому недоступна команда повышения прав. Кадры сохранены без изменения размера, RGB совпадает с выводом QEMU.

| ARM64 · Ввод с экранной клавиатуры | ARM64 · Результат подсчёта |
| --- | --- |
| ![Ввод в Words на ARM64](media/orbita-dec24-arm64-words-numeric.webp) | ![Подсчёт слов и символов на ARM64](media/orbita-dec24-arm64-words-result.webp) |

Orbita Phone ARM64, QEMU `virt`, одно ядро Cortex-A72, 384 МиБ памяти, VirtIO GPU 480×1040, масштаб 1. После подтверждения установки [пример Words](apk.md#на-телефоне-arm64) открыт из APK. Введено `12 345`. До нажатия на «Посчитать» оба счётчика остаются на нуле, затем обработчик DEX выводит два слова и шесть символов. Отключение «Пробелы» меняет результат на пять символов. Файлы сохранены из QEMU без масштабирования. Проверка `scripts/qemu-arm-apps.py --suite words` охватывает этот тестовый APK и доступные ему компоненты Android.

| JAR до подтверждения | Результат запуска JAR | Вывод ELF и PE | Результат запуска PE |
| --- | --- | --- | --- |
| ![Классы в order.jar](media/orbita-dec24-arm64-java-review.webp) | ![Вывод order.jar](media/orbita-dec24-arm64-java-run.webp) | ![Терминал ARM64 с примерами Linux и Windows](media/orbita-dec24-arm64-compat-transcripts.webp) | ![Окно с выводом hello.exe](media/orbita-dec24-arm64-compat-run.webp) |

Телефон ARM64 работает в QEMU `virt` на одном Cortex-A72 с 384 МиБ ОЗУ, VirtIO GPU 480×1040, масштаб 1. Примеры из репозитория исполняют гостевые интерпретаторы [Java](java.md#на-телефоне-arm64) и [x86-64](compat.md#запуск-x86-64-в-госте-aarch64). У `order.jar` три класса и пять методов. После нажатия «Запустить» получено `Items 3 = 447`. У примеров Linux и Windows намеренно разные коды завершения, 23 и 27. В обоих сценариях проверены точные байты перенаправленного вывода на временном диске.

### Готовый APK разработчика

Один [официальный выпуск](apk-release.md) Appliberated Hello World Self-Aware
1.1.0 под лицензией MIT. Оба телефона получили исходный файл без пересборки.
Виртуальные машины работали без сети с отдельными временными томами.
Разрешение 480×1040, масштаб 1, программная растеризация и VirtIO GPU.

| x86-64, UEFI, Q35, два процессора, 768 МиБ | ARM64, Virt, Cortex-A72, 384 МиБ |
| --- | --- |
| ![Android-приложение формирует приветствие по данным профиля Orbita](media/orbita-dec24-x86-hello.webp) | ![Сообщение из DEX после удержания внутри Activity](media/orbita-dec24-arm64-hello-message.webp) |

Приложение получает `unknown` вместо серийного номера и `0` вместо
уровня API Android. Во втором кадре оно скопировало текст в память этой
Activity. Системный буфер, сеть и учётные записи для DEX недоступны.

<a id="dec24-handset"></a>

## 24 декабря 2026 года · Телефон ARM64, стеклянные значки и браузер

Все снимки получены через QMP из работающих гостей QEMU. В первой группе — отдельное ядро [Orbita Phone для AArch64](arm-phone.md), плата virt, Cortex-A72, один vCPU и 384 МиБ ОЗУ. Экран VirtIO GPU 480×1040, программный рендер, масштаб 1.

| Главный экран без модема | Белый индикатор во время жеста | Прогноз с локального сервера |
| --- | --- | --- |
| ![Главный экран без модема](media/orbita-dec24-61-arm-home.webp) | ![Белый индикатор во время жеста](media/orbita-dec24-61-arm-indicator.webp) | ![Прогноз с локального сервера](media/orbita-dec24-61-arm-forecast.webp) |

| Центр управления | Раскрытие уведомлений | Светлая тема после перезапуска |
| --- | --- | --- |
| ![Центр управления](media/orbita-dec24-61-arm-controls.webp) | ![Раскрытие уведомлений](media/orbita-dec24-61-arm-notices.webp) | ![Светлая тема после перезапуска](media/orbita-dec24-61-arm-restored.webp) |

| Виртуальная сеть 4G | 3G и зарядка | Авиарежим |
| --- | --- | --- |
| ![Виртуальная сеть 4G](media/orbita-dec24-61-arm-status.webp) | ![3G и зарядка](media/orbita-dec24-61-arm-charging.webp) | ![Авиарежим](media/orbita-dec24-61-arm-flight.webp) |

В браузере код страницы выполнил `fetch` после загрузки HTML. Слева в верхнем ряду нет батареи, поскольку источник питания не задан. Последний ряд показывает эмуляцию модема в отдельном сеансе с `-icount shift=0,sleep=on`. Кадр подтверждает переход в авиарежим. Под параллельной сборкой на хосте иногда истекало время ожидания команд связи.

### Настройка значков на x86-64

Здесь телефон загружен через UEFI. Экран VirtIO GPU 480×1040, программный рендер, масштаб 1. В `scripts/qemu-personalize.py` сверяются значения цвета обоев, выбранного акцента, размера и прозрачности в профиле на диске.

| Прозрачные символы | Цвет с обоев | Предпросмотр цвета |
| --- | --- | --- |
| ![Прозрачные символы](media/orbita-dec24-61-style-glass.webp) | ![Цвет с обоев](media/orbita-dec24-61-style-loupe.webp) | ![Предпросмотр цвета](media/orbita-dec24-61-style-picked.webp) |

| Своя насыщенность и размер | Тот же профиль после входа |
| --- | --- |
| ![Своя насыщенность и размер](media/orbita-dec24-61-style-selected.webp) | ![Тот же профиль после входа](media/orbita-dec24-61-style-reboot.webp) |

### Воспроизведение и веб-страницы на x86-64

Два первых кадра получены на том же экране телефона с виртуальным AC97. Проверены обложка из MP3 и пауза в центре управления. В браузере проверялись локальные страницы и тестовый видеопоток HLS.

| Плеер и обложка | Управление после выхода из плеера |
| --- | --- |
| ![Плеер и обложка](media/orbita-dec24-61-audio-playing.webp) | ![Управление после выхода из плеера](media/orbita-dec24-61-audio-controls.webp) |

| Мобильная страница | Подсказки при вводе | Переход по ссылке | Обновляемый плейлист |
| --- | --- | --- | --- |
| ![Мобильная страница](media/orbita-dec24-61-web-harbor.webp) | ![Подсказки при вводе](media/orbita-dec24-61-web-choices.webp) | ![Переход по ссылке](media/orbita-dec24-61-web-cards-0.webp) | ![Обновляемый плейлист](media/orbita-dec24-61-hls-played.webp) |

Для четырёх кадров браузера показана область телефона 600×1024 из GOP 1920×1080, исходное смещение 660×28. Ниже виден весь рабочий стол. Программная отрисовка, масштаб 1.

| Меню приложений | Папка после двойного щелчка |
| --- | --- |
| ![Меню приложений](media/orbita-dec24-61-pc-launcher.webp) | ![Папка после двойного щелчка](media/orbita-dec24-61-pc-opened.webp) |

| Выбор остановки | Видео до завершения передачи | После перемотки |
| --- | --- | --- |
| ![Выбор остановки](media/orbita-dec24-61-pc-web-chosen.webp) | ![Видео до завершения передачи](media/orbita-dec24-61-pc-hls-buffered.webp) | ![После перемотки](media/orbita-dec24-61-pc-hls-seek.webp) |

Проверки сайтов воспроизводятся с помощью `scripts/qemu-web.py --layers`. Для видео используются `scripts/qemu-hls.py --adaptive --progressive` на ПК и вариант `--live` с телефонным образом. Эти тесты охватывают локальные примеры.

<a id="dec24-prism"></a>

## 24 декабря 2026 года · Интерактивное стекло, музыка и видео

| Рабочий стол | Меню и поиск | Список после жеста |
| --- | --- | --- |
| ![Рабочий стол](media/orbita-dec24-prism-venus-desktop.webp) | ![Меню и поиск](media/orbita-dec24-prism-venus-launcher.webp) | ![Список после жеста](media/orbita-dec24-prism-venus-list.webp) |

QEMU x86-64, 1280×800, масштаб 1. Снимки окна SDL на отдельном X-сервере. В `scripts/qemu-venus.py --cold --launcher` отключён дисковый кэш Mesa. Пока очередь Vulkan занята, VirGL выводит рабочий стол. В этом прогоне Mesa llvmpipe вернул 65 536 из 65 536 контрольных пикселей без расхождений. После прогрева работает Vulkan/Venus с выводом через VirtIO. В центральной выборке после жеста изменилось 56,1 % точек, при возврате в сетку расхождений не было. Проверка заканчивается сохранением `venus.txt` в OrbitaFS из терминала. Скорость аппаратных GPU здесь не измерялась.

| Индикатор скрыт | Захват жеста | Возврат из приложения | Отмена жеста |
| --- | --- | --- | --- |
| ![Индикатор скрыт](media/orbita-dec24-prism-home.webp) | ![Захват жеста](media/orbita-dec24-prism-handle.webp) | ![Возврат из приложения](media/orbita-dec24-prism-lift.webp) | ![Отмена жеста](media/orbita-dec24-prism-lift-reversed.webp) |

| Начало жеста | Продолжение жеста | Центр управления | Смена темы |
| --- | --- | --- | --- |
| ![Начало жеста](media/orbita-dec24-prism-pull-30.webp) | ![Продолжение жеста](media/orbita-dec24-prism-pull-65.webp) | ![Центр управления](media/orbita-dec24-prism-controls.webp) | ![Смена темы](media/orbita-dec24-prism-controls-light.webp) |

| Настройка кнопок | После перезагрузки | Терминал в режиме разработчика |
| --- | --- | --- |
| ![Настройка кнопок](media/orbita-dec24-prism-editor.webp) | ![После перезагрузки](media/orbita-dec24-prism-reboot-panel.webp) | ![Терминал в режиме разработчика](media/orbita-dec24-prism-terminal.webp) |

Телефон UEFI x86-64, 480×1040, VirtIO 2D, программный рендерер, масштаб 1. В `scripts/qemu-mobile.py` отсутствуют батарея и модем. Строка состояния в этом случае содержит часы и кнопку настроек. Сценарий удерживает шторку в двух положениях, меняет яркость и тему, тянет окно вверх и отменяет возврат домой. В `scripts/qemu-center.py` изменения применяются, сохраняются и сбрасываются.

| Поворот по датчику | Нагрузка |
| --- | --- |
| ![Поворот по датчику](media/orbita-dec24-prism-right.webp) | ![Нагрузка](media/orbita-dec24-prism-side-activity.webp) |

| Сотовая сеть | Авиарежим |
| --- | --- |
| ![Сотовая сеть](media/orbita-dec24-prism-side-controls.webp) | ![Авиарежим](media/orbita-dec24-prism-side-flight.webp) |

Для `scripts/qemu-sensors.py` включены виртуальные датчики, модем и батарея. Здесь кадры повёрнуты в логическую ориентацию 1040×480 без масштабирования. Уровень сигнала и оператор поступают с виртуального модема. Действия и доступность сети проверяются после поворота.

| Медиатека | Плеер на ПК |
| --- | --- |
| ![Медиатека](media/orbita-dec24-prism-pc-audio-library.webp) | ![Плеер на ПК](media/orbita-dec24-prism-pc-audio-playing.webp) |

| Музыкальные записи | Открытая запись | Управление воспроизведением | Другой трек |
| --- | --- | --- | --- |
| ![Музыкальные записи](media/orbita-dec24-prism-audio-library.webp) | ![Открытая запись](media/orbita-dec24-prism-audio-playing.webp) | ![Управление воспроизведением](media/orbita-dec24-prism-audio-controls.webp) | ![Другой трек](media/orbita-dec24-prism-audio-second.webp) |

В `scripts/qemu-audio.py` выход AC97 записывается в тестовый WAV. Сценарий измеряет активные интервалы, проверяет тишину при паузе и закрытии плеера и возобновление воспроизведения после возвращения на домашний экран. На ПК используется GOP 1920×1080, на телефоне VirtIO 2D 480×1040, масштаб 1.

| Plyr в настольном браузере | После перемотки |
| --- | --- |
| ![Plyr в настольном браузере](media/orbita-dec24-prism-pc-player-ready.webp) | ![После перемотки](media/orbita-dec24-prism-pc-player-seek.webp) |

| Plyr на телефоне | Возврат в портретный режим |
| --- | --- |
| ![Plyr на телефоне](media/orbita-dec24-prism-phone-player-ready.webp) | ![Возврат в портретный режим](media/orbita-dec24-prism-phone-player-restored.webp) |

| Переход к выбранному кадру | Завершение воспроизведения |
| --- | --- |
| ![Переход к выбранному кадру](media/orbita-dec24-prism-phone-player-seek-logical.webp) | ![Завершение воспроизведения](media/orbita-dec24-prism-phone-player-ended-logical.webp) |

В `scripts/qemu-web-player.py` версия Plyr 3.8.3 управляет воспроизведением из JavaScript. Локальный HTTP-стенд отдаёт страницу и файл. Кадры сверяются с декодированием FFmpeg. Растровые размеры и масштаб те же, горизонтальные мобильные кадры показаны в ориентации пользователя. Это проверка открытого веб-плеера на конкретном видео. Работу YouTube она не подтверждает.

| Состав APK | Вычисление 6 × 7 | Обработка деления на ноль |
| --- | --- | --- |
| ![Состав APK](media/orbita-dec24-prism-review.webp) | ![Вычисление 6 × 7](media/orbita-dec24-prism-integer-result.webp) | ![Обработка деления на ноль](media/orbita-dec24-prism-integer-division.webp) |

| W64DevKit | JSON из make2compdb.exe |
| --- | --- |
| ![W64DevKit](media/orbita-dec24-prism-windows-version.webp) | ![JSON из make2compdb.exe](media/orbita-dec24-prism-windows-output.webp) |

| Версия gunzip | Распакованный текст |
| --- | --- |
| ![Версия gunzip](media/orbita-dec24-prism-debian-version.webp) | ![Распакованный текст](media/orbita-dec24-prism-debian-output.webp) |

Сценарии `scripts/qemu-android.py` и `scripts/qemu-compat-upstream.py`. APK Integer использует небольшой набор Android API и DEX в режиме интерпретации. Подпись тестового APK проверяется на хосте. В гостевой ОС проверка подписи ещё не реализована. На ПК проверены две консольные утилиты в заданных режимах. Подробности и ограничения собраны в [описании APK](apk.md) и [отчёте совместимости](compatibility-progress.md).

<a id="dec24-prism-tools"></a>

## 24 декабря 2026 года · Настройка стекла и действия приложений

| Стеклянные значки | Жест переключения | Выбор оттенка | После перезагрузки |
| --- | --- | --- | --- |
| ![Стеклянные значки](media/orbita-dec24-prism-glass.webp) | ![Жест переключения](media/orbita-dec24-prism-tone-contact.webp) | ![Выбор оттенка](media/orbita-dec24-prism-violet.webp) | ![После перезагрузки](media/orbita-dec24-prism-reboot.webp) |

`scripts/qemu-personalize.py` проверяет управление прозрачностью, цветом и размером значков. После перезагрузки с тем же виртуальным диском считаны тёмный тон, оттенок 311°, насыщенность 71%, сила стекла 68% и размер 86%.

| USB-метрики включены | Отключён виртуальный кабель |
| --- | --- |
| ![USB-метрики включены](media/orbita-dec24-prism-usb-connected.webp) | ![Отключён виртуальный кабель](media/orbita-dec24-prism-usb-unplugged.webp) |

`scripts/qemu-usb-debug.py` проверяет включение режима разработчика, подключение и отключение виртуального порта, прекращение передачи после выключения отладки и новый сеанс после перезапуска. На телефоне x86-64 UEFI разрешение 480×1040, программный вывод через VirtIO 2D, масштаб 1.

| Открытие папки с рабочего стола | Калькулятор из APK на ПК |
| --- | --- |
| ![Открытие папки с рабочего стола](media/orbita-dec24-prism-pc-opened.webp) | ![Калькулятор из APK на ПК](media/orbita-dec24-prism-pc-integer-result.webp) |

На ПК x86-64 UEFI используется GOP 1920×1080, программная отрисовка, масштаб 1. В первой проверке выполнен двойной щелчок по «Документам». Пример APK на ПК развёрнут по F11, после нажатий 6, ×, 7, = получено 42.

<a id="dec24-sensors"></a>

## 24 декабря 2026 года · Свет, наклон и поворот телефона

| Телефон в покое | Смещение блика | Шторка без модема | Смена темы |
| --- | --- | --- | --- |
| ![Телефон в покое](media/orbita-dec24-sensors-home.webp) | ![Смещение блика](media/orbita-dec24-sensors-reflected.webp) | ![Шторка без модема](media/orbita-dec24-sensors-controls.webp) | ![Смена темы](media/orbita-dec24-sensors-controls-light.webp) |

| График кадров | Показания датчиков | Клавиша громкости | Входящий звонок | После приближения |
| --- | --- | --- | --- | --- |
| ![График кадров](media/orbita-dec24-sensors-activity.webp) | ![Показания датчиков](media/orbita-dec24-sensors-readings.webp) | ![Клавиша громкости](media/orbita-dec24-sensors-volume.webp) | ![Входящий звонок](media/orbita-dec24-sensors-incoming.webp) | ![После приближения](media/orbita-dec24-sensors-awake.webp) |

QEMU, x86-64 UEFI, программный рендерер, масштаб 1. Телефон использует VirtIO 2D 480×1040. В первом сценарии подключены батарея, виртуальный модем и [датчики](sensors.md). В сценарии с центром управления нет ни батареи, ни сотового модема. Условные индикаторы скрыты. Тестовые координаты, номер и оператор поступают из эмулятора.

Сценарий `scripts/qemu-sensors.py` подаёт наклон на 42° и 24°, сверяет смещение блика в доке и возвращает телефон в исходное положение. Затем проверяет реакцию на освещённость, сохранение настроек, повороты и попадания после них, блокировку экрана в разговоре и подавление уже нажатого указателя при пробуждении. `scripts/qemu-mobile.py` проверяет жесты шторки, обе темы и яркость.

| Камера после поворота направо | Медиатека |
| --- | --- |
| ![Камера после поворота направо](media/orbita-dec24-sensors-camera-right-logical.webp) | ![Медиатека](media/orbita-dec24-sensors-library-right-logical.webp) |

| Снимок при повороте налево | Видеоплеер |
| --- | --- |
| ![Снимок при повороте налево](media/orbita-dec24-sensors-viewer-left-logical.webp) | ![Видеоплеер](media/orbita-dec24-sensors-video-left-logical.webp) |

Гостевые кадры повёрнуты в логическую ориентацию 1040×480 без масштабирования. Сценарий `scripts/qemu-media-rotation.py` передаёт аппаратные координаты панели и проверяет действия в горизонтальной ориентации.

| Выбор SVG в picture | Перед нажатием | CSS-анимация после нажатия |
| --- | --- | --- |
| ![Выбор SVG в picture](media/orbita-dec24-sensors-picture-web-ready.webp) | ![Перед нажатием](media/orbita-dec24-sensors-motion-web-ready.webp) | ![CSS-анимация после нажатия](media/orbita-dec24-sensors-motion-web-changed.webp) |

Здесь [браузер](browser.md) работает в мобильном окне GOP 600×1024. Убраны только внешние поля вывода 1920×1080. `scripts/qemu-web.py` загружает страницы по HTTP, сверяет запросы и положение элементов. На странице парома проверены перемещение на 118 пикселей, обработчики наблюдателей, прокрутка и сохранение адреса.

| HLS до последнего ответа сервера | Проверка содержимого JAR |
| --- | --- |
| ![HLS до последнего ответа сервера](media/orbita-dec24-sensors-hls-buffered.webp) | ![Проверка содержимого JAR](media/orbita-dec24-sensors-java-review.webp) |

| Вызов между классами Java | Результат программы Windows |
| --- | --- |
| ![Вызов между классами Java](media/orbita-dec24-sensors-java-order.webp) | ![Результат программы Windows](media/orbita-dec24-sensors-compat-result.webp) |

| Вывод sbase echo для Linux и Windows |
| --- |
| ![Вывод sbase echo для Linux и Windows](media/orbita-dec24-sensors-sbase-output.webp) |

ПК использует GOP 1920×1080 в масштабе 1. Проверки выходных данных выполняются по журналу гостя и файлам на тестовом диске. Получение первого кадра [HLS](video.md) проверяется до передачи последнего сегмента. У [Java](java.md) и [интерпретатора x86-64](compat.md) ограниченный набор инструкций и системных вызовов. Запуск нескольких программ не доказывает общую совместимость.

<a id="dec24-motion"></a>

## 24 декабря 2026 года · Касание, съёмка и приложения

| Значок камеры и быстрые настройки | Плашка под пальцем | Выбор оттенка | Сохранённый вид |
| --- | --- | --- | --- |
| ![Значок камеры и быстрые настройки](media/orbita-dec24-motion-home.webp) | ![Плашка под пальцем](media/orbita-dec24-motion-tone-contact.webp) | ![Выбор оттенка](media/orbita-dec24-motion-violet.webp) | ![Сохранённый вид](media/orbita-dec24-motion-reboot.webp) |

| Камера в меню ПК | Переключатели и док |
| --- | --- |
| ![Камера в меню ПК](media/orbita-dec24-motion-launcher.webp) | ![Переключатели и док](media/orbita-dec24-motion-controls.webp) |

| Видоискатель | Запись клипа | Фото и видео в медиатеке | Ролик HLS в браузере |
| --- | --- | --- | --- |
| ![Видоискатель](media/orbita-dec24-motion-camera-live.webp) | ![Запись клипа](media/orbita-dec24-motion-camera-record.webp) | ![Фото и видео в медиатеке](media/orbita-dec24-motion-camera-library.webp) | ![Ролик HLS в браузере](media/orbita-dec24-motion-ts-hls-played.webp) |

| Vue 3 | Выбор маршрута | Назад | Вперёд |
| --- | --- | --- | --- |
| ![Vue 3](media/orbita-dec24-motion-vue-web-ready.webp) | ![Выбор маршрута](media/orbita-dec24-motion-vue-web-changed.webp) | ![Назад](media/orbita-dec24-motion-vue-web-back.webp) | ![Вперёд](media/orbita-dec24-motion-vue-web-result.webp) |

| Тот же маршрут на React 19 | Отправка формы |
| --- | --- |
| ![Тот же маршрут на React 19](media/orbita-dec24-motion-react-web-changed.webp) | ![Отправка формы](media/orbita-dec24-motion-post-web-result.webp) |

| Сведения об APK | Начальное значение | Нажатие +7 | Нажатие −3 |
| --- | --- | --- | --- |
| ![Сведения об APK](media/orbita-dec24-motion-review.webp) | ![Начальное значение](media/orbita-dec24-motion-counter-20.webp) | ![Нажатие +7](media/orbita-dec24-motion-counter-27.webp) | ![Нажатие −3](media/orbita-dec24-motion-counter-24.webp) |

| APK на ПК | Java и проверка вывода на ПК |
| --- | --- |
| ![APK на ПК](media/orbita-dec24-motion-desktop-counter-27.webp) | ![Java и проверка вывода на ПК](media/orbita-dec24-motion-java-redirect.webp) |

| Камера закрыта | Java на телефоне |
| --- | --- |
| ![Камера закрыта](media/orbita-dec24-motion-camera-hidden.webp) | ![Java на телефоне](media/orbita-dec24-motion-java-jar.webp) |

Все кадры получены через QMP в QEMU 10.0.13 с TCG. Масштаб интерфейса 1×.
На ПК используется программный рендер и GOP 1920×1080. Снимки страниц
и окно APK обрезаны до области приложения. Портретные снимки камеры,
оформления, Java и APK сделаны на VirtIO 2D с экраном 480×1040.
Мобильные страницы и HLS сняты в профиле 600×1024 внутри GOP 1920×1080.
Чёрные поля вокруг экрана удалены.

В `scripts/qemu-personalize.py` проверяются удержание, смещение,
отпускание и запись настроек в OrbitaFS до и после перезапуска.
`scripts/qemu-camera.py --portrait` проверяет съёмку и остановку
источника при выходе. Камера эмулируется. Локальный сервер
`scripts/qemu-web.py` регистрирует запросы и события навигации,
`scripts/qemu-hls.py --ts` сверяет кадры с FFmpeg и выдачу PCM.
Для Java и APK использованы [собственные примеры](java.md) и
[проверки установки, выполнения и удаления](apk.md).

<a id="dec24-glass"></a>

## 24 декабря 2026 года · Стекло, оформление и вход

| Цветные значки | Стекло в тёмном меню | Стекло в светлом меню |
| --- | --- | --- |
| ![Цветные значки](media/orbita-dec24-glass-launcher.webp) | ![Стекло в тёмном меню](media/orbita-dec24-glass-clear.webp) | ![Стекло в светлом меню](media/orbita-dec24-glass-clear-day.webp) |

| Оттенок и насыщенность | Настройка истории уведомлений на ПК |
| --- | --- |
| ![Оттенок и насыщенность](media/orbita-dec24-glass-appearance.webp) | ![Настройка истории уведомлений на ПК](media/orbita-dec24-glass-edit-notices.webp) |

| Телефон с 4G | Оформление | Стекло | Свой оттенок |
| --- | --- | --- | --- |
| ![Телефон с 4G](media/orbita-dec24-glass-status.webp) | ![Оформление](media/orbita-dec24-glass-customize.webp) | ![Стекло](media/orbita-dec24-glass-glass.webp) | ![Свой оттенок](media/orbita-dec24-glass-violet.webp) |

| Размер 86% | Сохранённый вид | Браузер в доке | Сброс порядка |
| --- | --- | --- | --- |
| ![Размер 86%](media/orbita-dec24-glass-selected.webp) | ![Сохранённый вид](media/orbita-dec24-glass-reboot.webp) | ![Браузер в доке](media/orbita-dec24-glass-arrange.webp) | ![Сброс порядка](media/orbita-dec24-glass-restored.webp) |

| Касание нижней кромки | После затухания | Возврат домой | Уведомления |
| --- | --- | --- | --- |
| ![Касание нижней кромки](media/orbita-dec24-glass-handle.webp) | ![После затухания](media/orbita-dec24-glass-faded.webp) | ![Возврат домой](media/orbita-dec24-glass-lift.webp) | ![Уведомления](media/orbita-dec24-glass-notifications.webp) |

| Быстрые настройки | Светлая тема | Изменение состава | Перетаскивание |
| --- | --- | --- | --- |
| ![Быстрые настройки](media/orbita-dec24-glass-controls.webp) | ![Светлая тема](media/orbita-dec24-glass-controls-light.webp) | ![Изменение состава](media/orbita-dec24-glass-editor.webp) | ![Перетаскивание](media/orbita-dec24-glass-draft.webp) |

| Сохранённый порядок | Штатные плитки | Передача статистики | Адаптер отключён |
| --- | --- | --- | --- |
| ![Сохранённый порядок](media/orbita-dec24-glass-reboot-panel.webp) | ![Штатные плитки](media/orbita-dec24-glass-reset.webp) | ![Передача статистики](media/orbita-dec24-glass-usb-connected.webp) | ![Адаптер отключён](media/orbita-dec24-glass-usb-unplugged.webp) |

| После Super+L | Выбор профиля | Пользователи после входа |
| --- | --- | --- |
| ![После Super+L](media/orbita-dec24-glass-first-lock.webp) | ![Выбор профиля](media/orbita-dec24-glass-first-choose.webp) | ![Пользователи после входа](media/orbita-dec24-glass-reboot-settings.webp) |

| Экран блокировки | Смена сети и зарядка | Ввод кода |
| --- | --- | --- |
| ![Экран блокировки](media/orbita-dec24-glass-mobile-lock.webp) | ![Смена сети и зарядка](media/orbita-dec24-glass-mobile-lock-charging.webp) | ![Ввод кода](media/orbita-dec24-glass-mobile-passcode.webp) |

### Страницы и медиатека

| Preact и два модуля | Событие и запрос JSON | Отправленная форма |
| --- | --- | --- |
| ![Preact и два модуля](media/orbita-dec24-glass-web-ready.webp) | ![Событие и запрос JSON](media/orbita-dec24-glass-web-changed.webp) | ![Отправленная форма](media/orbita-dec24-glass-web-result.webp) |

| Смешанный альбом | Создание альбома |
| --- | --- |
| ![Смешанный альбом](media/orbita-dec24-glass-photos-library.webp) | ![Создание альбома](media/orbita-dec24-glass-photos-new-album.webp) |

| Плеер и субтитры | Переход по времени MP4 | Ролик HLS в браузере |
| --- | --- | --- |
| ![Плеер и субтитры](media/orbita-dec24-glass-video-info.webp) | ![Переход по времени MP4](media/orbita-dec24-glass-avc-seek.webp) | ![Ролик HLS в браузере](media/orbita-dec24-glass-hls-played.webp) |

| Медиатека | Встроенное видео | Результат формы | Поиск по HLS |
| --- | --- | --- | --- |
| ![Медиатека](media/orbita-dec24-glass-phone-photos-library.webp) | ![Встроенное видео](media/orbita-dec24-glass-phone-web-ready.webp) | ![Результат формы](media/orbita-dec24-glass-phone-web-result.webp) | ![Поиск по HLS](media/orbita-dec24-glass-phone-hls-seek.webp) |

Кадры получены через QMP в QEMU/TCG x86-64 с OVMF и программным рендером
при масштабе 100%. Рабочий стол использует GOP 1920×1080. Для страницы
и медиатеки показана область окна. На телефоне с VirtIO 2D поверхность
имеет размер 480×1040. В тестах перемещения, браузера и медиатеки использован
также запасной вывод GOP, из которого вырезана область телефона 600×1024.
WebP созданы из PPM без изменения масштаба. На кадрах разных проверок
использованы фон «Прилив» или «Люмен» и текущие показания гостевых часов.

`qemu-mobile.py` проверяет жесты и клавиатуру, `qemu-phone.py` перенос в док
и сброс, `qemu-center.py` и `qemu-personalize.py` чтение настроек после
перезагрузки. Оттенок при контрольном касании составил 311°, насыщенность
71%, стекло 68%, размер 86%. Скрипт прочёл эти значения прямо на диске
до и после перезапуска. `qemu-usb-debug.py` проверяет поток метрик
отдельного FTDI. `qemu-accounts.py` использует только тестовые имена
и отдельные виртуальные диски.

Сценарии `qemu-web.py`, `qemu-photos.py`, `qemu-media.py --avc` и
`qemu-hls.py` работают с локально подготовленными файлами и сервером.
Факт открытия URL проверяется по запросам HTTP и закладке на диске,
а перемотка видео проверяется сравнением с эталонными кадрами FFmpeg.
[Браузер](browser.md) · [Форматы видео](video.md) · [Медиатека](photos.md).

<a id="dec24-line"></a>

## 24 декабря 2026 года · Управление звонками

| Входящий | Принят | Домой | Цифры | Журнал |
| --- | --- | --- | --- | --- |
| ![Кнопки ответа](media/orbita-dec24-line-incoming.webp) | ![Таймер](media/orbita-dec24-line-answer.webp) | ![Зелёные часы](media/orbita-dec24-line-on-call-home.webp) | ![Тональный набор](media/orbita-dec24-line-keypad.webp) | ![Пропущенный](media/orbita-dec24-line-missed.webp) |

| Проверка номера перед вызовом | Повторный вызов |
| --- | --- |
| ![Номер](media/orbita-dec24-line-review.webp) | ![Состояние линии](media/orbita-dec24-line-outgoing.webp) |

![Телефон на ПК без модема](media/orbita-dec24-line-phone-pc.webp)

QEMU 10.0.13, TCG, q35, 4 vCPU x86-64, масштаб 100%, программный
растр, полный кадр QMP в WebP. На телефоне VirtIO 2D 480×1040 и
`scripts/qemu-devices.py --calls`. Скрипт проверяет смену цвета и
положения кнопок, локальные AT-команды, ответы модема и отсутствие
номеров в журнале загрузки. На ПК GOP 1920×1080, команда `open phone`
без модема. [Как повторить проверку](mobile-devices.md).

<a id="dec24-devices"></a>

## 24 декабря 2026 года · Показания устройств

| Батарея и 4G | Зарядка и 3G | Без батареи и SIM | Исходящий |
| --- | --- | --- | --- |
| ![Дома](media/orbita-dec24-devices-status.webp) | ![Низкий заряд](media/orbita-dec24-devices-charging.webp) | ![Нет SIM](media/orbita-dec24-devices-empty-slot.webp) | ![Набор](media/orbita-dec24-devices-call-done.webp) |

| Рабочий стол с батареей | Уровень и контроллер |
| --- | --- |
| ![Индикатор](media/orbita-dec24-power-terminal.webp) | ![Сведения о питании](media/orbita-dec24-power-settings.webp) |

| Браузер | Центр управления | Режим полёта | Настройки |
| --- | --- | --- | --- |
| ![Приложение](media/orbita-dec24-devices-browser.webp) | ![В сети](media/orbita-dec24-devices-controls.webp) | ![Без радиосвязи](media/orbita-dec24-devices-flight-controls.webp) | ![Радиосеть](media/orbita-dec24-devices-network.webp) |

QEMU 10.0.13, TCG, q35, 4 vCPU x86-64. Телефон использует VirtIO 2D
480×1040, ПК использует GOP 1920×1080, программный растр с масштабом
100%. Полные кадры QMP преобразованы в WebP. Первые три получены
через `scripts/qemu-devices.py` без E1000, остальные с E1000. Все
показания батареи и модема получены от [виртуальных устройств](mobile-devices.md).
Вызов 5551 прошёл через состояния набора, ожидания, соединения и отбоя
в локальной модели, без передачи аудио.

<a id="dec24-panels"></a>

## 24 декабря 2026 года · Жесты и панели телефона

| Шторка на 30% | На 65% | Быстрые настройки | Смена темы | Возврат домой |
| --- | --- | --- | --- | --- |
| ![Касание](media/orbita-dec24-panel-pull-30.webp) | ![Продолжение](media/orbita-dec24-panel-pull-65.webp) | ![Быстрые настройки](media/orbita-dec24-panel-controls.webp) | ![День](media/orbita-dec24-panel-controls-light.webp) | ![Удержание](media/orbita-dec24-panel-lift.webp) |

QEMU 10.0.13, TCG, q35, 4 vCPU, x86-64, без сети. Программная отрисовка,
вывод через VirtIO 2D, 480×1040, масштаб 100%. Кадры получены через QMP,
затем преобразованы в WebP. Проверка `scripts/qemu-mobile.py` сопоставляет
пиксели при удержании шторки над Терминалом, изменении яркости и темы,
после закрытия центра и после отмены жеста «Домой». Светлая точка
показывает позицию пальца. [Сценарий и команды](vm.md#проверка-касаний-через-qmp).

| Сохранение и второе сообщение | «В папке» | После смахивания | «Открыть» |
| --- | --- | --- | --- |
| ![История](media/orbita-dec24-panel-alerts.webp) | ![Выделен Notes.txt](media/orbita-dec24-panel-in-files.webp) | ![Осталось одно](media/orbita-dec24-panel-swipe-done.webp) | ![Текст](media/orbita-dec24-panel-in-editor.webp) |

Во втором прогоне подключена E1000 с QEMU user networking. Остальные
параметры изображения те же. В Терминале выполнены `notify Orbita OS`
и `edit /home/user/Notes.txt`. В Редакторе введено `On the go`, затем
Ctrl+S. В левом центре нажатие «В папке» открыло домашний каталог с
выделенным файлом. Вновь открыли шторку, смахнули сообщение Терминала,
нажали «Открыть» у сохранённого файла и сверили текст.

<a id="dec24-portrait"></a>

## 24 декабря 2026 года · Домашний экран и два набора значков

| Без сети | С проводной сетью | Браузер | Терминал |
| --- | --- | --- | --- |
| ![Тёмная тема](media/orbita-dec24-portrait-home.webp) | ![Светлая тема](media/orbita-dec24-portrait-home-light.webp) | ![Браузер](media/orbita-dec24-portrait-browser.webp) | ![Терминал](media/orbita-dec24-portrait-terminal.webp) |

| Приложения в тёмной теме | Приложения в светлой теме |
| --- | --- |
| ![Тёмные значки](media/orbita-dec24-flat-launcher.webp) | ![Светлые значки](media/orbita-dec24-flat-launcher-day.webp) |

Все кадры получены в QEMU 10.0.13, q35, TCG, 4 vCPU, 768 МиБ, масштаб
100%, без кадрирования. Для телефона использован VirtIO 2D с одним
выходом 480×1040 и абсолютным планшетом, для рабочего стола GOP
1920×1080. Исходные PPM из QMP преобразованы в WebP. Команда
`theme light` меняла всю тему во время работы.

`scripts/qemu-mobile.py` проверяет в том числе размер поверхности,
контраст в области часов, правых индикаторов и зоны жестов, запуск
приложений и возврат к прежней сетке свайпом снизу. В первом прогоне
сетевого адаптера и батареи не было. Во втором подключён e1000,
поэтому справа виден глобус. Модем и аккумулятор в этих кадрах
не эмулировались.

<a id="dec24-displays"></a>

## 24 декабря 2026 года · Несколько экранов

| Расстановка на карте | Выбор роли второго монитора |
| --- | --- |
| ![Настройки](media/orbita-dec24-display-settings-1.webp) | ![Режим расширения](media/orbita-dec24-display-roles-1.webp) |

![Подтверждение на новом главном экране](media/orbita-dec24-display-confirm-2.webp)

| Повтор с сохранением пропорций | Главный экран |
| --- | --- |
| ![Зеркало 1280×800](media/orbita-dec24-display-mirrored-1.webp) | ![Оригинал 1024×768](media/orbita-dec24-display-mirrored-2.webp) |

QEMU 10.0.13, q35, TCG, 4 vCPU, 768 МиБ. Программный растр, вывод через
VirtIO 2D, для каждого экрана свой планшет, масштаб интерфейса и выходов
100%. Первый кадр вырезан из снимка QMP по области 914×624 от 155,76.
Остальные кадры показывают всю поверхность соответствующего выхода.

В [проверке с D-Bus](displays.md) `scripts/qemu-displays.py` переставил
экраны мышью, подтвердил главный со второго планшета, выбрал лимит
24 FPS и проверил на диске 74 байта профиля с CRC. Самый короткий интервал
из серии в 102 отправки составил 41 666 мкс с округлением вниз. Таймер вернул
1024×768 после пробы 1280×720. У зеркала поля чёрные, 16 873 из 17 176
точек при сравнении с ближайшим пикселем оригинала попали в допуск
(суммарная разность RGB до 58 при билинейном выводе). Откат по нажатию
на сдвинутой копии, при повороте на 90° и увеличении до 125% проверяет
обратное преобразование указателя. После отключения, подключения и
холодной загрузки сохранённые параметры восстановились.

При 1 vCPU прошёл тот же сценарий с синхронным рендером. Проверены
92 отправки с минимумом 41 666 мкс и 16 871 точка в допуске. Эти данные
характеризуют передачу буферов виртуальному устройству. Для измерения
задержки на физическом мониторе нужен отдельный стенд.

<a id="dec24-photos"></a>

## 24 декабря 2026 года · Фото

| Галерея после экспорта | Просмотр |
| --- | --- |
| ![Галерея](media/orbita-dec24-photos-library.webp) | ![Пейзаж](media/orbita-dec24-photos-lake.webp) |
| **Увеличение двойным щелчком** | **Сведения и гистограмма** |
| ![Деталь](media/orbita-dec24-photos-detail.webp) | ![Данные](media/orbita-dec24-photos-info.webp) |

| Телефон | Сведения | Поворот | Галерея |
| --- | --- | --- | --- |
| ![Снимок](media/orbita-dec24-phone-photos-lake.webp) | ![Сведения](media/orbita-dec24-phone-photos-info.webp) | ![Поворот](media/orbita-dec24-phone-photos-portrait.webp) | ![Новая копия](media/orbita-dec24-phone-photos-library.webp) |

QEMU 10.0.13, TCG, q35, 768 МиБ, Software/GOP 1920×1080, масштаб 100%.
Из кадров QMP взяты окно 914×624 от точки 474,219 и телефон 600×1024
от точки 660,28. Снимки сделаны при 4 vCPU. Повторная проверка на
1 vCPU использовала синхронный режим. На компьютере открытие файла
двойным кликом по значку проверено отдельно от просмотра папки `album`.
В обоих профилях проверены двойное нажатие, возврат к исходному виду,
переход к следующему снимку, изменение размера при открытии сведений
и запись избранного. Образец `alpine.png` сохранил 1 221 157 исходных
байт. У повёрнутой копии 720×1280 совпали все 921 600 пикселей RGB.

Тест использует Pillow, `target/orbita-pkg.img` и временный диск.
Команды запуска из корня проекта

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
cargo kernel --locked
python3 -B scripts/qemu-photos.py --out target/photos-desktop
python3 -B scripts/qemu-photos.py --out target/photos-single --single
cargo kernel --locked --features phone --target-dir target/orbita-vm-phone
python3 -B scripts/qemu-photos.py --out target/photos-phone \
  --efi target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi
```

[Управление и форматы](photos.md) · [Параметры оформления](ui-customization.md#photos)

<a id="dec24-vulkan"></a>

## 24 декабря 2026 года · Vulkan в госте

| Рабочий стол | Меню приложений |
| --- | --- |
| ![Рабочий стол Vulkan](media/orbita-dec24-vulkan-shell.webp) | ![Приложения](media/orbita-dec24-vulkan-launcher.webp) |
| **Видео с субтитрами** | **После сброса виртуального адаптера** |
| ![Видео](media/orbita-dec24-vulkan-video.webp) | ![GOP](media/orbita-dec24-vulkan-reset-calc.webp) |

Кадры окна SDL в отдельном Xvfb на Linux. QEMU 10.0.13, q35, TCG,
4 vCPU, 768 МиБ, OVMF, virtio-tablet и AC’97. Первые три кадра сняты
при 1280×800, 1×, Vulkan через Venus, Mesa llvmpipe 1.3.305, вывод
через ресурс virtio-gpu. Последний кадр снят при 1920×1080, 1×,
CPU/GOP после штатного сброса в специальной сборке.

При перемещении курсора и закрытии меню на неизменившейся минуте
оригиналы RGB совпали по всей поверхности. В отдельном запуске
между двумя снимками сменилась минута и изменилась только зона часов.
После закрытия терминала также восстановился исходный фон.
[Повторяемая проверка команд и файлов](drivers/virtio-gpu-backends.md#проверка-в-qemu)
отдельно требует завершённых кадров, совпадения 65 536 значений и
записи файла с клавиатуры. Кадры перед сохранением в WebP получены
из окна гостя, сравнение выполнялось до кодирования.

<a id="dec24-video"></a>

## 24 декабря 2026 года · видео

| Пауза, субтитры, канал громкости | Контекстное меню |
| --- | --- |
| ![Кадр](media/orbita-dec24-video-paused.webp) | ![Панель](media/orbita-dec24-video-menu.webp) |
| **VirGL · исходный кадр окна** | **VirGL · полный экран** |
| ![Окно](media/orbita-dec24-gl-frame1.webp) | ![F11](media/orbita-dec24-gl-full.webp) |

| Телефон | Сведения | Весь рабочий стол после F11 в GOP |
| --- | --- | --- |
| ![Мобильный плеер](media/orbita-dec24-phone-video-first.webp) | ![Данные ролика](media/orbita-dec24-phone-video-info.webp) | ![Полный экран](media/orbita-dec24-video-full.webp) |

QEMU 10.0.13, TCG, q35, 4 vCPU, 768 МиБ, AC’97 с отключённым
выводом на хост, virtio-tablet, масштаб 100%. На GOP исходный экран
1920×1080. Из QMP PPM вырезаны окно 832×526 с позиции 516,265 и
телефон 600×1024 с позиции 660,28. После перемотки на секунду
проверялась смена изображения. Скрытие субтитров изменило область
текста при неизменном центре кадра. На компьютере программа проверила
F11, Esc и открытие меню, на телефоне тап по центральной кнопке.
В обеих системах после Ctrl+S, Ctrl+→ и ещё одного Ctrl+S прочитаны
два файла в OrbitaFS. Они совпали с JPEG №12 и №13, считая с нуля.
Повторное чтение первого файла дало прежние 1236 байт.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
cargo kernel --locked
python3 -B scripts/qemu-media.py --out target/video-desktop
cargo kernel --locked --features phone --target-dir target/orbita-vm-phone
python3 -B scripts/qemu-media.py --out target/video-phone \
  --efi target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi
```

Для отдельной проверки VirGL запущен такой же диск `seed-media`,
устройство `-vga none -device virtio-vga-gl -display sdl,gl=on`,
Xvfb и Mesa llvmpipe 25.0.7. Зафиксированы capset 1 и 2, запись
`gui first frame on GPU`, открытие `open video /home/user/light.avi`,
смена кадра и текста, F11 и восстановление окна. В этом режиме QMP
не предоставляет поверхность. Сохранено содержимое окна вывода SDL
1280×800 через X11. Замеров производительности физических GPU нет.

<a id="dec24-browser"></a>

## 24 декабря 2026 года · браузер

| Новая вкладка | Недавние страницы |
| --- | --- |
| ![Старт](media/orbita-dec24-browser-home.webp) | ![Локальный HTTP](media/orbita-dec24-browser-recent.webp) |
| **Документ после HTTP 302, 103 и распаковки gzip** | **Загрузки и переход в папку** |
| ![Обсерватория](media/orbita-dec24-browser-page.webp) | ![Загрузки](media/orbita-dec24-browser-downloads.webp) |
| **Переключение вкладок** | **Поиск, масштаб и приватность** |
| ![Обзор](media/orbita-dec24-browser-tabs.webp) | ![Параметры](media/orbita-dec24-browser-settings.webp) |

| Мобильная панель | Ввод адреса | Документ из OrbitaFS | Вкладки |
| --- | --- | --- | --- |
| ![Старт](media/orbita-dec24-phone-browser.webp) | ![Ввод](media/orbita-dec24-phone-browser-address.webp) | ![Документ](media/orbita-dec24-phone-browser-document.webp) | ![Вкладки](media/orbita-dec24-phone-browser-two-tabs.webp) |

Оба гостя используют QEMU TCG, Software/GOP, масштаб 100%, 1920×1080.
Кадры рабочего стола обрезаны до окна 936×656 с полями, телефона до
области 600×1024. Прямое преобразование QMP PPM в WebP.
На компьютере `scripts/qemu-browser.py` использует e1000 и локальный
HTTP-сервер на случайном порту. Проверяются адрес после перенаправления,
закладка, индекс загрузок и все 322 байта документа через повторное
монтирование временного образа в режиме чтения. Переход между вкладками
не вызвал дополнительного GET. В `scripts/qemu-phone.py` сеть отключена.
Путь `/home/user/readme.md` введён касаниями. Проверены обе рамки активной
карточки, текст и возврат к первой вкладке. Это отдельная проверка
мобильной оболочки x86-64 в QEMU, физический телефон не использовался.

```bash
cargo build --locked --release -p orbita-build --example gui_workflow_disk
cargo kernel --locked
cargo kernel --locked --features phone --target-dir target/orbita-vm-phone
python3 -B scripts/qemu-browser.py --out target/browser-review
python3 -B scripts/qemu-phone.py --out target/phone-review
```

Требуются `target/orbita-pkg.img` и OVMF. Скрипты ожидают новые каталоги
вывода. Параметры `--code`, `--vars` и `--qemu` принимают локальные пути.

<a id="dec24-terminal"></a>

## 24 декабря 2026 года · терминал и экранная клавиатура

QEMU q35 TCG, OVMF, 4 vCPU, 768 МиБ, Software/GOP 1920×1080,
100%. Рабочая область терминала показана с небольшим полем вокруг окна.

| Во второй вкладке `cd /etc`, `pwd` и `ls` | Поиск `etc` через Ctrl+Shift+F |
| --- | --- |
| ![Разные каталоги](media/orbita-dec24-term-tabs.webp) | ![Четыре вхождения](media/orbita-dec24-term-output.webp) |
| **После команды `theme light`** | **Скопировали двойным щелчком имя network.toml и Ctrl+Shift+C** |
| ![Светлое окно](media/orbita-dec24-term-light.webp) | ![Команда echo](media/orbita-dec24-term-copy.webp) |
| **Меню вкладок и команд** | **Два увеличения шрифта** |
| ![Меню](media/orbita-dec24-term-options.webp) | ![Масштаб](media/orbita-dec24-term-large.webp) |

В отдельном запуске телефонного профиля `scripts/qemu-phone.py` нажал
каждую букву команды `echo orbita`, пробел и клавишу возврата через
виртуальный планшет. Проверка сопоставила пиксели аргумента и ответа
в разных строках на экране 600×1024.

<img src="media/orbita-dec24-terminal-command.webp" width="366" alt="Над экранной клавиатурой ряд стрелок и модификаторов, в терминале показан результат echo">

<a id="dec24-editor"></a>

## 24 декабря 2026 года · редактор и уведомления на телефоне

QEMU q35 TCG, 4 vCPU, 768 МиБ, OVMF, AHCI, Software/GOP 1920×1080
при масштабе 100%. Кадры обрезаны вокруг окна и по границам
телефонной области 600×1024.

| Ctrl+H и поиск Orbit | Заменили оба вхождения на Orbita, увеличили до 120% |
| --- | --- |
| ![Поиск](media/orbita-dec24-editor-replace.webp) | ![После замены](media/orbita-dec24-editor-applied.webp) |
| **Вкладки с HTML и CSS своего окна** | **Меню «Вид» в светлой теме** |
| ![Подсветка CSS](media/orbita-dec24-editor-code.webp) | ![Выделили слово двойным щелчком](media/orbita-dec24-editor-menu.webp) |

В CSS изменили ширину вкладок с 192 до 156 пикселей.
Сохранение через Ctrl+S применило параметры в открытом окне.
На снимке остались доступны все три документа.

![После изменения параметра](media/orbita-dec24-editor-reload.webp)

С виртуального планшета открыли Редактор, набрали текст с физической
клавиатуры гостя и добавили `ok` экранными клавишами. Два отдельных
запуска с проверкой записи и поиска.

| После нажатия «Сохранить» | Совпадение в последней строке |
| --- | --- |
| ![Уведомление в строке состояния](media/orbita-dec24-editor-banner.webp) | ![Поиск на телефоне](media/orbita-dec24-editor-result.webp) |

| Повторное сохранение, Ctrl+T | Касание уведомления вернуло к документу |
| --- | --- |
| ![Новая вкладка](media/orbita-dec24-tap-before.webp) | ![Вкладка с заметкой](media/orbita-dec24-tap-after.webp) |

<a id="dec24-repeat"></a>

## 24 декабря 2026 года · повторная загрузка оформления

Два вызова `ui calculator reload` через историю Терминала с интервалом меньше полутора секунд.
Видна одна карточка, в истории одна запись об успешном применении и приветствие.
QEMU q35 TCG, OVMF, AHCI, 4 vCPU, 768 МиБ, Software/GOP 1920×1080, 100%.
Справа фрагмент следующего кадра с раскрытым центром управления.

| Терминал и результат | Уведомления |
| --- | --- |
| ![Дважды применён один дизайн](media/orbita-dec24-repeat.webp) | ![История](media/orbita-dec24-notice-history.webp) |

<a id="dec24-calc"></a>

## 24 декабря 2026 года · калькулятор и меню приложений

Кадры из двух загрузок QEMU q35 TCG, 4 vCPU, 768 МиБ, OVMF, AHCI,
Software/GOP 1920×1080 при 100%. Окна обрезаны по границам,
телефон занимает 600×1024 в центре того же буфера.

| Обычный режим | Инженерный режим | Записи разных режимов |
| --- | --- | --- |
| ![200 плюс 15 процентов](media/orbita-dec24-calc-percent.webp) | ![Расчёт в градусах](media/orbita-dec24-calc-degree.webp) | ![История](media/orbita-dec24-calc-log.webp) |

В первом окне сохранили 1375 в память, вернули через Ctrl+R,
набрали `200+15` и нажали %. Щелчок по названию режима открыл
инженерную клавиатуру. Из истории вернули расчёт в градусах.
Через «Правка» скопировали ответ и вставили в очищенное поле,
затем сменили тему.

| Светлая тема | Свой радиус кнопок | Сенсорный ввод |
| --- | --- | --- |
| ![После вставки](media/orbita-dec24-calc-light.webp) | ![Радиус 24 пикселя](media/orbita-dec24-calc-custom.webp) | ![Касания в госте](media/orbita-dec24-calc-touch.webp) |

В «Вид → Править HTML и CSS» сменили `--key-radius` с 7 на 24 px.
Ctrl+S применил дизайн, история осталась доступна и новый расчёт
`cos(60)+10` дал `10.5`. В телефонном профиле через virtio-tablet
нажали sin, 3, 0, ), +, 9, √x и =. Ответ `3.5` остался доступен
в истории. Проверка не охватывает физические устройства.

Дополнительно `scripts/qemu-workspace.sh` в госте с 512 МиБ и qemu64
проверил вложенную папку, CRLF после вырезания и вставки, запуск
скрипта, поиск команд, переход к черновику и обмен с калькулятором.
После двух вычислений и возврата к первой записи через стрелки
терминал записал в `/home/user/calc-proof.txt` точные байты
`calc:-13.676543210987654321098766`. Результат прочитан из образа AHCI.

![Изменение CSS прямо в гостевой ОС](media/orbita-dec24-calc-draft.webp)

<a id="dec24-files"></a>

## 24 декабря 2026 года · Проводник и рабочий стол

Кадры QMP из Orbita на QEMU q35 с TCG, 4 vCPU, 768 МиБ, OVMF,
виртуальным планшетом и AHCI. Вывод Software/GOP 1920×1080 при 100%.
Области окон и телефонного экрана обрезаны по границе без изменения масштаба.

| Выделение в сетке | Тот же файл после переключения на список |
| --- | --- |
| ![Фотография и сведения о ней](media/orbita-dec24-files-selected.webp) | ![Подписи списка и просмотр](media/orbita-dec24-files-list.webp) |
| **Картинка для калькулятора** | **Значок тега и ширина панели после загрузки с диска** |
| ![Alpine в настройках](media/orbita-dec24-icons-assigned.webp) | ![Сохранённые настройки Проводника](media/orbita-dec24-files-restored.webp) |

Через правый клик добавили `Alpine.png` в коллекцию. Из Настроек применили
картинку к калькулятору и выполнили `icon tag work @Alpine`. После
`ui files edit` поменяли в редакторе `--sidebar-width` с 212 на 252 px
и сохранили. После загрузки с копии того же диска панель и назначения
сохранились. Затем выполнили `icon calculator default`, `ui files reset`,
создали пустую папку `TestEmpty` и переименовали `MoveThis` в `Moved`.
При следующей загрузке проверили возвращение исходной ширины, отсутствие
старого файла и сохранение пользовательского значка у метки.

![Папка, созданная через меню рабочего стола и открытая двойным щелчком](media/orbita-dec24-double-folder.webp)

В портретном профиле 600×1024 удержали фотографию, установили PNG,
открыли «Обзор» и дважды провели вверх по списку значков «Рабочих».
Коснулись последнего варианта `Alpine`. Значок появился рядом с названием
метки, в журнале подтверждена запись в OrbitaFS.

| Длительное нажатие | Импорт | Назначение |
| --- | --- | --- |
| ![Действия с фото](media/orbita-dec24-hold-photo.webp) | ![Уведомление о добавлении](media/orbita-dec24-phone-import.webp) | ![Изменённый значок](media/orbita-dec24-mobile-tagged.webp) |

[Проводник](explorer.md) · [Сохранение файлов](fs-mirror.md) ·
[Настройка макетов](ui-customization.md)

<a id="dec24-region"></a>

## 24 декабря 2026 года · настройки и работа с диском

Два запуска QEMU q35, TCG, 4 vCPU, 768 МиБ, OVMF и Software/GOP.
Исходные кадры 1920×1080 при масштабе 100% взяты через QMP.
Для пар с настройками оставлена область окон в исходном масштабе.
Во втором запуске использована копия диска OrbitaFS после синхронизации.

| Данные адаптера e1000 | Вставка в Редактор через Ctrl+V |
| --- | --- |
| ![Проводное соединение](media/orbita-dec24-network.webp) | ![Содержимое буфера](media/orbita-dec24-pasted.webp) |
| **Разрешения баннеров** | **Ночной свет после перезапуска** |
| ![Уведомления](media/orbita-dec24-day-notice.webp) | ![Расписание](media/orbita-dec24-night-restored.webp) |

Проверили смену UTC на Токио, расписание 21:00–07:00 и шаблон
перевода `locale new de-DE`, затем `locale load de-DE`. Восстановлены
UTC+09:00, 45% и английские подписи шаблона из 26 ключей. Остальные
строки остались на русском. В поле поиска региона набрали `moscow`,
нажали Enter для открытия списка и ещё раз для подтверждения. На часах
в Токио было 09:48, в Москве 03:48. Фильтр автоматически включился.
Затем вернули встроенный перевод, выключили расписание через `night 0`
и сменили тему.

| Переключение региона с активным расписанием | Полный список в светлой теме |
| --- | --- |
| ![Москва и ночной свет](media/orbita-dec24-selected.webp) | ![Прокрутка к текущему городу](media/orbita-dec24-day-zones.webp) |
| **Настройка панели** | **Курсор и значки** |
| ![Режим панели](media/orbita-dec24-day-desk.webp) | ![Выбор приложения](media/orbita-dec24-day-ico.webp) |

В третьем чистом запуске проверили, что команда `theme light`
в открытом через Ctrl+Alt+T Терминале переключает тему и не попадает
в активный поиск города. После Alt+F4 первый запрос `tokyo` сохранился
и вернул один результат с UTC+09:00.

[Правила поясов и интервалов](desktop-design.md) ·
[Пакеты перевода](localization-packs.md)

<a id="dec24"></a>

## 24 декабря 2026 года · оформление, уведомления и навигация

Виртуальная машина QEMU q35 с TCG, OVMF, Software/GOP 1920×1080.
Масштаб интерфейса 100%. Все кадры получены через QMP `screendump`
и сжаты в WebP. На рабочем столе 4 vCPU, 768 МиБ памяти и
`virtio-tablet`. Микшер проверялся с виртуальным AC’97 без вывода
на физическое устройство.

| Рабочий стол | Меню приложений по Super |
| --- | --- |
| ![Ночной фон](media/orbita-dec24-desktop.webp) | ![Приложения](media/orbita-dec24-launcher.webp) |
| **После смены темы** | **Центр с уведомлениями** |
| ![Светлая панель](media/orbita-dec24-day-center.webp) | ![История](media/orbita-dec24-center-notice.webp) |
| **Настройки до правки** | **Кнопки окна после правки оболочки** |
| ![Штатное оформление](media/orbita-dec24-appearance.webp) | ![Вариант dots](media/orbita-dec24-dots.webp) |
| **Изменение ширины панели** | **Отказ при неверном значении** |
| ![Применённый CSS](media/orbita-dec24-edit-settings.webp) | ![Ошибка в CSS](media/orbita-dec24-bad-settings.webp) |
| **После перезапуска** | **Микшер после перезапуска** |
| ![Ширина восстановлена](media/orbita-dec24-restored.webp) | ![Общий уровень сохранён](media/orbita-dec24-sound.webp) |

[Дневной фон без открытых окон](media/orbita-dec24-day.webp)

В госте открыли `ui settings edit`. Изменили ширину панели с 232
до 274 px, затем вставили ошибку `274xpx` и снова сохранили файл.
После перезапуска с прежним диском остались панель 274 px, светлая
тема и уровень мастера 48%. Отдельно проверили стиль кнопок окна
`dots` через `ui shell edit`. [Описание схемы](ui-customization.md).

На отдельной машине без постоянного диска `scripts/qemu-notice-burst.py`
отправил пять событий. Разница с исходным фоном в четырёх первых
проверяемых полосах составила 100%, в пятой 0%. При включении
«Не беспокоить» и после выхода из него все пробы над фоном дали 0%.
Эти два кадра уменьшены до 960×540.

| Четыре последних события | После включения «Не беспокоить» |
| --- | --- |
| ![До включения](media/orbita-dec24-four.webp) | ![После](media/orbita-dec24-quiet.webp) |

### Портретная область гостя

Для телефонного профиля показана область 600×1024 с левого верхнего
угла (660, 28) без изменения масштаба. 2 vCPU и 512 МиБ. Тест
`scripts/qemu-phone.py` проверял загрузку таблиц страниц, запуск второго
ядра, переходы по касанию, выполнение `echo orbita` экранной клавиатурой,
перестановку значков удержанием и возврат в список разделов.

| Домой | Ввод команды | Смахивание сверху |
| --- | --- | --- |
| ![Сетка](media/orbita-dec24-phone-home.webp) | ![Терминал](media/orbita-dec24-phone-command.webp) | ![Плитки](media/orbita-dec24-phone-center.webp) |
| **Перенос Браузера в док** | **Поиск по настройкам** | **Оформление** |
| ![Редактирование](media/orbita-dec24-phone-arrange.webp) | ![Список](media/orbita-dec24-phone-settings.webp) | ![Палитра и обои](media/orbita-dec24-phone-appearance.webp) |

<a id="dec23"></a>

## 23 декабря 2026 года · рабочий стол и телефон

Кадры из гостя во время разработки [обновления](desktop-update.md).
QEMU q35, TCG, OVMF, программный вывод UEFI GOP 1920×1080.
Снимки получены через QMP screendump и перекодированы в WebP
в исходном разрешении. В настольном профиле 4 vCPU и 768 МиБ,
для сценария калькулятора 512 МиБ. Масштаб 100%, кроме отмеченных
кадров с масштабом 125%. Телефонный профиль работает с 2 vCPU
и 512 МиБ, портретная область 600×1024 по центру кадра. Клики
и жесты передавались виртуальным планшетом virtio-tablet.

| Меню приложений | Светлая тема и настройки дока, 125% |
| --- | --- |
| ![Поиск и сетка](media/orbita-dec23-launcher.webp) | ![Панель, курсор и док](media/orbita-dec23-desktop.webp) |
| **Подтверждение масштаба 125%** | **Звуковые каналы после перезапуска с AC’97** |
| ![Таймер отката](media/orbita-dec23-scale.webp) | ![Сохранённые уровни микшера](media/orbita-dec23-mixer.webp) |
| **Сведения о пакете до установки** | **Общий прогресс в терминале и уведомлении** |
| ![Подтверждение для images](media/orbita-dec23-review.webp) | ![Запись пакета](media/orbita-dec23-progress.webp) |
| **Отмена повторной установки через Ctrl+C** | **Запуск с диска после отмены и перезагрузки** |
| ![Сообщение об отмене](media/orbita-dec23-cancel.webp) | ![Фото после отключения диска доставки пакетов](media/orbita-dec23-reboot.webp) |
| **Браузер со вкладками** | **Уведомление о сохранении страницы** |
| ![Стартовая страница](media/orbita-dec23-browser.webp) | ![Файл и папка в центре уведомлений, кадр до добавления вкладок](media/orbita-dec23-notice.webp) |
| **Первый двойной щелчок по файлу** | **Второй двойной щелчок по фото** |
| ![Открытие Alpine из рабочего стола](media/orbita-dec23-photo.webp) | ![Увеличенный фрагмент](media/orbita-dec23-zoom.webp) |
| **Последний кадр AVI** | **Восстановление результата из истории** |
| ![Клип Spiral в проигрывателе](media/orbita-dec23-video.webp) | ![Калькулятор и окно терминала](media/orbita-dec23-calc.webp) |
| **Телефонная оболочка** | **Команда с экранной клавиатуры** |
| ![Домашний экран](media/orbita-dec23-phone.webp) | ![Команда echo и ответ в терминале](media/orbita-dec23-keyboard.webp) |

Снимок уведомления получен на промежуточной сборке до добавления
вкладок. Сценарий калькулятора дополнительно сверяет сохранённый
в файл результат побайтно. [Телефонный сценарий](vm.md) проверяет
смену экранов и вывод команды по пикселям гостя.

## Архив снимков рабочего стола

## Проверки пакетов SDK на ПК

В следующих кадрах [браузер SDK](sdk-browser.md) и [Servo](browser-servo.md)
запущены с указанными версиями пакетов и параметрами QEMU. Отдельные
сценарии для [встроенного браузера](browser.md) приведены выше.

## Servo в окне браузера, 23 декабря 2026

![HTML со стилями и результатом JS внутри Orbita](media/orbita-browser-servo.png)

QEMU q35, WHPX, 4 vCPU, 2560 МиБ, e1000, 17 пакетов, GOP 1920×1080,
масштаб 100%, тёмная тема. Кадр получен через QMP после трёх HTTP-ответов
200 на HTML, CSS и JS с локального сервера. Проверены сообщение JavaScript
`Orbita Servo JS 42`, цвета карточки и результата, одна загрузка без паники
и завершение браузера с кодом 0. [Как повторить тест](browser-servo.md).

[Выходное изображение самого Servo](media/orbita-servo-page.png) имеет размер
320×240. Это отдельная [проверка WebRender и Mesa](elf-graphics.md)
в WHPX на 2 vCPU и 2048 МиБ без масштабирования и оформления окна.

[Кадр example.com по HTTPS](media/orbita-servo-https.png) получен 23 декабря
2026 года в Servo 0.9.0, WHPX, 2 vCPU, 2048 МиБ, e1000, WebRender с Mesa
softpipe, 320×240 при 100%. Гость сам выполнил DNS, TCP и TLS.
[Условия и проверка PNG](elf-graphics.md#публичный-сайт-по-https).

## Поиск в интернете из Orbita, 23 декабря 2026

![Результаты поиска DuckDuckGo в Orbita](media/orbita-browser-search-results.png)

QEMU q35, WHPX, 4 vCPU, 1024 МиБ, e1000, 17 пакетов, GOP 1920×1080,
масштаб 100%, тёмная тема. Проверка проводилась на ядре с предыдущим
оформлением панели. Браузер получил по HTTPS страницу
`https://html.duckduckgo.com/html/?q=orbita`. Ответ HTTP 200,
33 391 байт за 2426 мс. Действовала политика CSP, поэтому использован
статический режим. Подписи All Regions и Any Time отображаются по одной
строке. Видны ссылки и описания результатов на русском и английском.

```sh
python scripts/qemu-browser-web.py --summary --capture --site search --site google-search --site youtube
```

Для запуска нужен также [стенд с QEMU и образом](../scripts/qemu-browser-web.py).
Кадр подтверждает отображение поисковой выдачи DuckDuckGo.

## Загрузка, меню и развёрнутое окно, 23 декабря 2026

| Этап загрузки пакетов | Меню на границе окна | Браузер после F11 |
| --- | --- | --- |
| ![Планета на орбите](media/orbita-boot-planet.png) | ![Меню рабочего стола](media/orbita-popup-contrast.png) | ![Светлая панель и адресная строка](media/orbita-panel-browser.png) |

Полные кадры QMP `screendump` в PNG. В обоих запусках QEMU q35,
WHPX, OVMF, 4 vCPU, 1 ГиБ, SSE2, Software/GOP 1920×1080, масштаб 1×,
17 пакетов, чистые виртуальные диски. В первом запуске снимки сделаны
по четырём маркерам загрузки. В таблице показан момент после
`esp fat mounted`. Положение планеты зависит от стадии запуска.

Во втором запуске приложение `browser` получило контрольную страницу
через HTTP из тестового сервера QEMU. Правая кнопка на рабочем столе
в точке (290, 405) открыла меню поверх границы окна. После Esc
и F11 снят кадр развёрнутого окна. Затем повторили действия после
`theme light` в терминале. При ширине 1920 px кнопки управления окном
остались в верхней полосе. Вместимость области страницы увеличилась.
Эта проверка охватывает поведение оболочки. Для контраста текста на
светлых и тёмных участках фона есть отдельный тест с проверкой пикселей.

## Видео, звук и просмотр фото, 23 декабря 2026

![Встроенный ролик на скорости 1,25×](media/orbita-video-speed.png)

QEMU q35 с WHPX, 4 vCPU, 512 МиБ, OVMF, Software/GOP 1920×1080,
масштаб 1×, AC’97 с записью в WAV. Это кадр QMP `video.ppm`
в формате PNG без обрезки. После закрытия Терминала продолжает
работать самостоятельный процесс `video`. В кадре демонстрационная
сцена 640×360, 30 кадров/с, H.264 с AAC-LC.

В этом прогоне использовались ядро SSE2 и 17 пакетов из `dm build`.
Копия FAT16 содержит дополнительное контрольное изображение, все
12 727 296 байт области пакетов совпадают с исходным образом.
[Сценарий](../scripts/qemu-media-ui.py) запущен с ключами
`--measure --audio --decoder --controls --detail`. До первого
снимка экрана в трёх интервалах при 1× замерено по 30,0 кадра/с,
при 1,25× ещё два интервала дали 37,8 и 37,5. За эти пять интервалов
приложение не пропустило ни одного кадра. Максимальный промежуток
между передачами составил 58 мс при 1× и 29 мс при 1,25×.
Счётчик отражает передачу кадров из плеера в SDK. Частота вывода
на монитор и стабильные 60 кадров/с в этой проверке не измерялись.

Проверены изменение скорости с клавиатуры, кнопкой и через меню,
пауза, шаг по кадру в обе стороны, громкость, отключение звука,
перемотка и возобновление по щелчку. Запись AC’97 разобрана отдельно
после прогона. В первых четырёх секундах WAV найден сигнал запуска
длительностью 436 мс с пиком 441 из 32767. На отрезке 53–55 с после
выхода из паузы пик составил 4019. Среди 192 000 отсчётов стерео
при 48 кГц не было участка тише пяти единиц длительностью от 1 мс.

![Центр Alpine.png после увеличения и меню Shift+F10](media/orbita-photo-zoom.png)

В той же ВМ открыт `Alpine.png` размером 1280×720. Пробел переключил
просмотр с целого снимка на область 640×360 из оригинала, в которой
одному пикселю файла соответствует один пиксель экрана. В кадре
QMP `images-menu.ppm` видно меню Shift+F10. Первая версия проверки
искала его внутри фотографии и остановилась. На этом кадре меню
расположено под фотографией. При сравнении с кадром до открытия меню
в правильной области изменились 123 227 цветовых компонентов.

В более раннем проходе [сценария](../scripts/qemu-media-ui.py) с
`--measure --audio --decoder --controls` и образом `pack-all --load-smoke`
до начала захвата кадров частота передачи в SDK составила 26,4–28,7
кадра/с при 1× и 33,0–37,4 при 1,25×. Сборка на хосте продолжалась.
Самый длинный интервал составил 123 мс. В консоли декодирование
240 кадров и 192 000 отсчётов заняло 2,936 с. Звук запуска длился
436 мс, пик 441 из 32767. После возобновления фильма пик составил
4019 из 32767. В этом прогоне проверены пауза, изменение скорости,
одиночные шаги, громкость, открытие и закрытие меню, перетаскивание
по шкале и возврат к воспроизведению по щелчку. Замер предшествует
группировке PCM и изменению отступов панели.

## Шесть приложений и обои Lagoon, 23 декабря 2026

![Шесть окон и фотография Alpine на рабочем столе](media/desktop-six-lagoon.png)

QEMU q35, WHPX, 4 vCPU, 512 МиБ, UEFI GOP, программная отрисовка,
1920×1080 и масштаб 100%. Кадр `stationary.png` получен через QMP.
Открыты Настройки, О системе, Изображения, Проводник, Монитор системы
и Калькулятор. Фоновую нагрузку создают два процесса чтения файлов.
Монитор и сведения о системе показывают 512 МиБ установленной памяти.
У Калькулятора есть кнопки сворачивания и закрытия.

В `scripts/qemu-parallel-ui.py` включены параметры `--load --wallpaper
lagoon --photo-fit --intervals 2 --pointer --drag-delay-ms 3`.
Для `Alpine.png` проверено соответствие фотографии по 97 точкам в каждой
из двух тем. Время вывода и задержки указаны в
[результатах замера](render-performance.md).

## Стили страниц и консоль браузера, 23 декабря 2026

Кадры QMP `screendump` на чистом виртуальном диске. QEMU WHPX, q35,
OVMF, 4 vCPU, 768 МиБ, e1000, Software/GOP 1920×1080, масштаб 1×.
Сценарий [qemu-sdk-browser.py](../scripts/qemu-sdk-browser.py) запускался с
`--styles --modules --video --react target/react-check/node_modules`.
HTTP-сервер хоста отдавал только файлы и данные. Весь разбор HTML,
вычисление CSS, запуск QuickJS и отрисовка выполнялись в госте.

| Кадр | Что проверил сценарий |
| --- | --- |
| [Путевой журнал](media/orbita-browser-styles.png) | Карточки получены из HTML с внешней таблицей стилей и `@import`. Сравнение пикселей двух колонок, переключение F9 без повторной загрузки, выбор видимой ссылки с клавиатуры и GET на `/style-ok`. |
| [Консоль](media/orbita-browser-console.png) | Тестовая страница намеренно вызвала исключение в первом скрипте. Второй загрузил модули, обновил прогноз по таймеру. Ctrl+Shift+J открыл журнал с ошибкой и двумя сообщениями. По ссылке браузер перешёл на `/measure-42`. |

Тот же прогон проверил ReactDOM 18, обновление состояния из ответа
`fetch` и переход на `/mounted-42`, передачу MP4 нативному плееру
и штатное закрытие обоих процессов.

Позднее повторный прогон с теми же параметрами проверил загрузку
трёх ресурсов через одно соединение HTTP/1.1. Импорт CSS использовал
Brotli. При открытии инспектора F12 изменилась высота документа.
Сценарий сверил цвет колонки и запрос `/compact?mode=narrow` из
`matchMedia`, затем закрыл панель и проверил восстановление цвета.

## Браузер, SDK и звук, 21–22 декабря 2026

QEMU WHPX, q35, OVMF, 4 vCPU, 512 МиБ, Software/GOP 1920×1080, масштаб
1×. Кадры получены через QMP `screendump` на отдельных чистых дисках.
Для внешнего HTTPS выбрана модель CPU max и включена сеть e1000.

| Кадр | Действия и наблюдения |
| --- | --- |
| [Браузер](media/orbita-browser.png) и [инспектор](media/orbita-devtools.png) | В [qemu-sdk-browser.py](../scripts/qemu-sdk-browser.py) HTTP-сервер отдаёт HTML и PNG. F12 открывает и закрывает панель, Tab и Enter переводят на маршрут. Проверены переход назад и закладки. |
| [React 18.3.1](media/orbita-react.png) | С флагом `--react` укажите каталог node_modules с production UMD React и ReactDOM 18. Страница создаёт ссылку с помощью `useState`. После нажатия Enter сервер зарегистрировал GET на `/mounted-42`. |
| [Google](media/orbita-google.png) | В адресной строке введён `https://www.google.com/`. Виден логотип, форма и русские подписи. Часть глифов отсутствует. На YouTube появились только служебные ссылки. |
| [Проверка версий](media/orbita-ports.png) | Сетевой запрос к пяти upstream-проектам. На кадре синхронная проверка из ранней сборки. Сейчас для того же режима доступен `ports --wait check all`. |
| [Два модуля Node.js](media/orbita-node-libs.png) | [qemu-web-ports.py](../scripts/qemu-web-ports.py) запрашивает сборку из терминала гостя. Журнал подтверждает выход фоновой задачи с кодом 0, повторный тест с диска и значение 42 при разборе строки. |
| [Меню Summit](media/orbita-menu.png) | Образ с hello, sysinfo, terminal и orbit-note из `sdk/ui-template`. После `bg orbit-note` клавиши Tab и Shift+F10 открыли меню на картинке. Enter изменил значение с 0 м на 100 м. |
| [Плеер MP4](media/orbita-mp4.png) | [qemu-media-ui.py](../scripts/qemu-media-ui.py) с `--audio` включает AC’97 и записывает WAV. Движение и пауза проверены по области видео, громкость по выходному сигналу. Флаг `--video` в тесте браузера проверяет передачу файла отдельному процессу. |

Для сетевых тестов хост только отдаёт файлы или предоставляет сетевое
подключение QEMU. Вёрстка страницы, исполнение JavaScript и декодирование
изображений выполняются пакетом browser внутри гостевой системы.

## Видео и фотографии, 21 декабря 2026

QEMU WHPX, q35, OVMF, четыре vCPU, 512 МиБ, Software/GOP, 1920×1080,
масштаб 1×. Обычное ядро и образ с 14 пакетами. Кадры получены
командой QMP `screendump` в одной загрузке на чистом диске.

| Плеер с демонстрацией | Просмотр файла с рабочего стола |
| --- | --- |
| ![Видеоплеер, позиция и шкала времени](media/orbita-video.png) | ![Окно фотографии с именем файла](media/orbita-images.png) |

[Сценарий](../scripts/qemu-media-ui.py) запускает оба процесса из
Терминала. Внутри изображения плеера изменились 60 298 компонент RGB.
После паузы кадр сохранился. Стрелки переместили воспроизведение вперёд
и вернули первый кадр с точностью до пикселя. Щелчок в середине шкалы
изменил кадр на паузе. После продолжения изменились 60 384 компоненты.
Просмотрщик получил фотографию 640×400 и сохранил картинку при повторном
снимке. Оба процесса закрылись по Ctrl+W с кодом 0.

## Шесть приложений SDK, 21 декабря 2026

QEMU на Windows с WHPX, q35, OVMF, 4 виртуальных CPU, 512 МиБ,
Software/GOP, 1920×1080, масштаб 1×. Сборка SSE2 с шестью
флагами автозапуска и обычным образом из 14 пакетов.
Снимки QMP сохранены в PNG с исходным разрешением.

| После вычисления 6 × 7 | После переключения темы |
| --- | --- |
| ![Калькулятор, Проводник, Монитор, Изображения, Настройки и О системе в тёмной теме](media/orbita-parallel-dark.png) | ![Те же окна и история вычислений в светлой теме](media/orbita-parallel-light.png) |

[Сценарий](../scripts/qemu-parallel-ui.py) разложил окна мышью через
QMP. Проверены шесть разных процессов в одной загрузке, работа таймера
Монитора, результат 42, смена темы в обе стороны и закрытие Настроек.
После ошибочной записи CSS область Калькулятора осталась побитово
прежней. Пустой допустимый CSS изменил её, а `ui reset calculator`
восстановил исходные пиксели. После `lang en`, `run hello` и нового
`bg settings` второе вычисление 8 − 3 дало 5 с двумя записями истории.
В отдельном прогоне Проводник перешёл на вторую страницу каталога,
открыл домашнюю папку и показал содержимое `hello-note.txt`.

После переключения языка Калькулятор скопировал результат 5 в буфер
обмена. Действия `e` в Проводнике и `i` в Настройках открыли полные
окна через `VIEW_OPEN`. Видны адрес корня, сведения о текущей папке,
раздел выбора языка и исправленные подписи графика Монитора. Часть
динамических строк пакетов остаётся на русском. Условия съёмки те же.

| Сведения о папке | Язык и ввод |
| --- | --- |
| ![Проводник и сведения о корневом каталоге](media/orbita-sdk-explorer.png) | ![Полные Настройки и выбор раскладки](media/orbita-sdk-settings.png) |

Сценарий `persistence` проверил обычную сборку без автозапуска окон.
Калькулятор открывался через поиск в лаунчере. После записи пустого
пользовательского CSS и второй загрузки с того же диска область
290×330 пикселей совпала с пользовательским вариантом, после
`ui reset calculator` со штатным. В обоих сравнениях отличий нет.
Проверка обнаружила зависимость от масштаба во время анимации открытия.
После исправления кэша шрифтов повторный прогон прошёл.

[Команды запуска](desktop-runtime.md) · [Время кадра и ввода](render-performance.md)

## Предыдущие снимки

Кадры из живого запуска, а не концепт интерфейса. Исходный профиль:
QEMU 10.0.13 (TCG), OVMF, q35/qemu64, 4 виртуальных CPU, 512 МиБ,
1920×1080, Software/UEFI GOP. Галерея обновлена в сборке
на базе [`da51f4f`](https://github.com/Nopass0/orbita/commit/da51f4f0d4bbbd8b1ea4663a47fd048b4f54e131)
с патчем счётчика обновлений гостя. Снимки из QMP screendump,
уменьшены до 1440×810 и перекодированы в WebP. VirGL, OpenGL-хост
и физическое железо не проверялись. «Обн/с» показывает обновления
гостя, а не частоту дисплея.

## 1. Рабочий стол

![Рабочий стол запущенной Orbita с верхней панелью и доком](media/qemu-desktop.webp)

## 2. Лаунчер

![Лаунчер Orbita после нажатия Super](media/qemu-launcher.webp)

## 3. Терминал

![Окно терминала Orbita, открытое клавишами Ctrl+Alt+T](media/qemu-terminal.webp)

## 4. Сохранение файла из вложенной папки

Снимок QMP на том же профиле Software/GOP, из сборки на базе
[`ec7252f`](https://github.com/Nopass0/orbita/commit/ec7252f1713b3b9b061622244d25df2d07922398)
с исправлением рабочего сценария; уменьшен до 1280×720.
За редактором видны Проводник и открытая подпапка. Тест дополнительно
сверяет содержимое файла на гостевом диске.

![Редактор с сохранённым a.txt во вложенной папке](media/qemu-workspace-editor.jpg)

## 5. Скрипт из той же папки

Этот кадр из [проверки main](https://github.com/Nopass0/orbita/actions/runs/47266072160)
`4877f6ab3edc70a89e6324eeb016621dbc995fdd`: QEMU q35/qemu64, 4 vCPU,
512 МиБ, Software/GOP, 1920×1080. Скриншот сохранён из QMP, уменьшен до
1280×720 и перекодирован в WebP. За терминалом остаются редактор и
Проводник. На кадре видно `sh run.sh` в подпапке с пробелом; правильность
пути, результатов скрипта и CRLF проверялась отдельно побайтно на диске.

![Терминал Orbita после запуска относительного скрипта во вложенной папке](media/qemu-workspace-script.webp)

## 6. История калькулятора

Кадр снят через QMP после двух нажатий стрелки вверх: калькулятор
восстановил `-(3+4)*2 = -14` после более нового расчёта `8+1`.
Исходное дерево съёмки `2ca102d8e1de907b42f0296e85b146a090729913`,
QEMU 10.0.13, q35/qemu64, 512 МиБ, Software/GOP, 1920×1080;
уменьшено до 1280×720. Гостевой результат проверен отдельно на диске.
[Что проверяет сценарий](base-apps.md#калькулятор-в-рабочем-столе).

![Предыдущий расчёт восстановлен из истории в калькуляторе Orbita](media/qemu-calculator-history.webp)

## 7. Возврат к черновику терминала

Кадр QMP из QEMU 10.0.13, q35/qemu64, 512 МиБ, Software/GOP,
1920×1080; уменьшен до 1280×720. Дерево сборки:
`e6a4904a3f3948a0f7c3b2b8548421300d5a527b`. После `sh run.sh`
терминал сохранил восстановленный черновик и скопированную команду
в два отдельных файла. [Побайтная проверка](base-apps.md#история-терминала).

![Терминал Orbita после возврата к черновику из истории](media/qemu-terminal-history.webp)

## 8. Поиск команды в терминале

Кадр QMP после повторного Ctrl+R: по запросу `run.sh` выбран более
старый результат `sh run.sh` во вложенном каталоге. QEMU 10.0.13,
q35/qemu64, 512 МиБ, Software/GOP; 1920×1080 уменьшено до 1280×720.
Дерево сборки до добавления этого кадра: `d84465a15b0834ea6d02d9ade74be91da3a10e2a`.
[Как проверяется поиск](base-apps.md#история-терминала).

![Поиск run.sh и найденная команда sh run.sh в терминале Orbita](media/qemu-terminal-search.webp)

## 9. Tab и буфер обмена в терминале

Кадр реального QEMU: в терминале уже выполнена вставленная команда
`echo payload > clip-run.txt`, а Tab дополнил ввод до `cat a.txt`.
Обе команды относятся к каталогу открытого файла. UI запущен на
Software/GOP, 1920×1080; снимок уменьшен до 1280×720.
[Что сверяется побайтно](base-apps.md#выделение-и-общий-текстовый-буфер).

![Tab дополнил команду и имя файла в оконном терминале Orbita](media/qemu-terminal-tab.webp)

## 10. Природные PNG-обои

Сгенерированные пейзажи, показанные **запущенной Orbita**, а не
наложенные на макет. Кадры из того же RAM-only Live-образа,
загруженного как USB в QEMU Software/GOP. Сценарий выбирает
оба варианта через настоящий гостевой ввод и статистически
сверяет необработанную область с независимым PNG-декодером.
[Профиль и порог сравнения](wallpaper-png.md).

![Альпийское озеро на рабочем столе Orbita](media/qemu-wallpaper-alpine.webp)
![Лесная река на рабочем столе Orbita](media/qemu-wallpaper-rainforest.webp)

## 11. Док

Кадры QEMU с настоящим виртуальным указателем (virtio-tablet):
незакреплённый калькулятор появляется в нижнем доке, при наведении
рисуется уменьшенное текущее содержимое окна. По ПКМ открывается
меню. Отдельная проверка подтверждает запись закрепления и закрытие
окна без удаления закреплённого значка.
[Ограничения миниатюр и состояние дока](dock.md).

![Миниатюра открытого калькулятора в доке Orbita](media/qemu-dock-preview.webp)
![Меню калькулятора по правой кнопке мыши](media/qemu-dock-menu.webp)

## 12. Скруглённые тени в VirGL

Гость QEMU действительно использует VirGL; OpenGL на хосте
обслуживал Mesa software renderer, а не физическая видеокарта.
Снимок получен чтением отрисованного framebuffer хоста при 1280×800.
У скруглённой карточки «Монитора» больше нет прямоугольной рамки;
мягкая тень сохраняется. [Что исправлено](graphics.md).

![Карточка Монитора Orbita после исправления тени, QEMU VirGL](media/qemu-virgl-monitor.webp)

## 13. Настройки и акцент

Кадр окна «Настройки» из рабочего VirGL-гостя (QEMU, Mesa software OpenGL,
1280×800), снят после изменения акцентного цвета. Совместимость и
задержки проверяются сценарием; на самом кадре их не измерить.
[Что измерялось](graphics.md#акцент-без-перестройки-обоев).

![Внешний вид системы после смены акцента в окне настроек Orbita](media/qemu-settings-appearance-virgl.webp)

## Повторить съёмку

Загрузи VM с профилем из CI, запиши serial в свежий файл и добавь
`-qmp unix:/tmp/orbita-qmp.sock,server=on,wait=off`.
Затем запусти из корня репозитория:

```bash
python3 scripts/gui-smoke.py --qmp /tmp/orbita-qmp.sock \
  --serial smoke.log --output target/gui-gallery --backend software \
  --capture-terminal
```

Без Unix-сокета сценарий можно запустить через `--qemu` и передать
после него команду QEMU с параметрами VM и serial, как описано
в [активных треках](quality-tracks.md#первый-сценарий). Флаг
`--capture-terminal` ставь перед `--qemu`. Тест проверяет смену кадра
после Super/Escape и после открытия терминала. Результаты и исходные
кадры: `result.json`, `desktop.ppm`, `launcher.ppm`, `closed.ppm`,
`terminal.ppm`.

## Десятичный калькулятор

Кадр QMP из QEMU 10.0.13 (q35/qemu64, UEFI GOP, 512 МиБ).
Исходный кадр 1920×1080 уменьшен до 1280×720 без дорисовки.
Сценарий `scripts/qemu-workspace.sh` с `ORBITA_GUI_CALCULATOR=1`
вводит выражение с точкой и запятой, возвращает результат
из истории и после копирования в терминал проверяет точные байты
`calc:-13.676543210987654321098766` на диске. База сборки — `2cf21e9`
с изменениями десятичного калькулятора.

![Реальный результат калькулятора Orbita с 24 дробными знаками в QEMU](media/qemu-calculator-decimal.webp)

## Переход по адресу в Проводнике

QMP-кадр из QEMU q35, qemu64, 4 vCPU, 512 МиБ, Software/GOP:
кадр сохранён в исходном размере 1920×1080. Переход сделан по
относительному адресу `./nested space` с клавиатуры. С этим исправлением
Проводник повторно использует результат первого чтения каталога.
Хостовый тест проверяет одно чтение каталога и один запрос статистики
тома вместо двух; время отклика на реальном ПК не измерялось.

![Проводник после перехода во вложенную папку с пробелом в имени](media/qemu-explorer-literal-address.webp)

## Настройки сети: подпись Wi-Fi

В госте QEMU q35/TCG, Software/GOP, 1920×1080, 4 vCPU, 512 МиБ,
открыты «Настройки → Сеть» в тёмной и светлой темах через virtio-tablet.
Подпись читается как `Wi-Fi` в обеих темах. Кадры обрезаны по границам
окна без перерисовки. Это проверка надписи, не работы адаптера Wi-Fi.

![Настройки сети, тёмная тема](media/qemu-settings-wifi-dark.webp)

![Настройки сети, светлая тема](media/qemu-settings-wifi-light.webp)

## Контраст кнопок в заголовке окна

Два запуска QEMU q35/TCG, 4 vCPU, 512 МиБ, Software/GOP, 1920×1080.
Слева исходная сборка, справа непрозрачные подложки. Сверху тёмная
тема на пёстрых обоях, снизу светлая на Alpine. На госте также
проверены цвета активного и неактивного окна, наведение и нажатие
кнопки закрытия через virtio-tablet. Геометрия целей не менялась,
дополнительное размытие не используется. Скорость не измерялась.

![Кнопки заголовка до и после в тёмной и светлой темах](media/qemu-title-buttons-contrast.webp)

## Выбор PNG-обоев в Software/GOP

Кадр после выбора «Альпийское озеро» в тестовом госте QEMU q35/TCG,
OVMF/GOP, 1920×1080 (уменьшен для документации). Снимок подтверждает
показываемую картинку, а не скорость кадра.
[Методика сравнения](graphics.md#softwaregop-тени-при-выборе-png-обоев).

![Альпийское озеро после выбора обоев в настройках Orbita](media/qemu-wallpaper-shadow-work.webp)


## Программные тени при выборе обоев

Гостевой QMP-кадр Software/GOP после выбора Alpine в тесте оптимизации
теней, QEMU/TCG 1920×1080, уменьшен для галереи.
[Результат и методика](graphics.md#softwaregop-общие-вычисления-тени-по-строке).

![Окно настроек с обоями Альпийское озеро](media/qemu-wallpaper-shadow-row-cache.webp)

## Подпись Wi-Fi в Центре управления

Четыре кадра QMP из QEMU q35/TCG, 4 vCPU, 512 МиБ, Software/GOP,
1920×1080. Сверху Центр управления, снизу «Настройки → Сеть»;
слева тёмная тема, справа светлая. Центр открыт кликом по часам,
тема переключена плиткой «Тема», а в Настройках мышью открыт раздел
«Сеть». В обоих местах одна подпись Wi-Fi, без знака вопроса.
Подключение к физическому Wi-Fi не проверялось.

![Wi-Fi в Центре управления и Настройках, обе темы](media/qemu-wifi-control-center.webp)

### Выбор PNG после ускорения центра скруглённых фигур

Настройки после выбора «Тропический лес»: реальный кадр QMP
software/GOP в QEMU при 1920×1080, 100%. На аналогичных снимках
до и после все пиксели ниже верхних 80 строк совпали. Измерение:
[профиль QEMU](graphics.md#cpu-центральная-область-скруглённого-прямоугольника).

![Настройки Orbita с PNG-обоями Тропический лес](media/qemu-wallpaper-rect-core.webp)

## Скруглённое стекло после выбора PNG

Настройки после выбора «Альпийское озеро», реальный кадр QMP в
Software/GOP 1920×1080, уменьшен для галереи. Сам кадр не измеряет
скорость; [сравнение двух сборок](graphics.md#cpu-центр-скруглённого-стекла-и-зерна)
проверяет полный RGB-кадр отдельно от замера времени.

![Стекло окна Настроек на фоне Альпийского озера](media/qemu-wallpaper-material-core.webp)

## Настройки с кэшем строк размытия

«Оформление» после клика по значку в доке. Системный фон не менялся.
Кадр QMP из дерева `25ba00ea`, QEMU Software/GOP, q35/TCG, 4 vCPU,
512 МиБ, 1920×1080; уменьшен до 1280×720. См.
[сценарий замера](graphics.md#softwaregop-строки-размытия-для-больших-панелей).

![Настройки оформления Orbita в QEMU Software/GOP](media/qemu-settings-backdrop-rows.webp)

## Первый выбор PNG после оптимизации блика

«Альпийское озеро» на первом подтверждённом кадре после клика в
Настройки → Оформление. QMP, Software/GOP, q35/TCG, 4 vCPU,
512 МиБ, 1920×1080, уменьшение до 1280×720. Снято на дереве
`d07901e3` (прогон B2 отчёта). Кадр показывает результат;
отклик измерен отдельно в [серии A/B/B/A](graphics.md#softwaregop-пропуск-невидимого-центра-блика).

![Настройки оформления Orbita после первого выбора Альпийского озера](media/qemu-wallpaper-highlight.webp)

## Выбор PNG с повторным использованием тени

Кадр четвёртого запуска обратной серии B/A/A/B после первого выбора
«Альпийского озера». Настоящий QMP-снимок гостя Software/GOP 1920×1080
уменьшен до 1280×720. Дерево сборки —
`3a87186b5d814aaef3659fe982c360c2727f403e`.
[Методика и обе серии](graphics.md#повторное-использование-горизонтальной-части-тени).

![Открытые Настройки оформления Orbita и альпийское озеро после первого выбора PNG](media/qemu-wallpaper-shadow-rows.webp)


### Рисованные обои: террасы и пиксельный замок

Гость x86-64 UEFI в QEMU q35, программный GOP, 1920×1080, масштаб 1×.
Снимки сохранены после выбора обоев на рабочем столе. В открытой области
100% отсчётов каждого кадра укладываются в порог теста при сравнении
с независимо декодированным PNG. Это не замер FPS.

![Рисовые террасы в Orbita](media/qemu-wallpaper-rice-terraces.webp)
![Пиксельный замок в Orbita](media/qemu-wallpaper-pixel-castle.webp)

### Раскладка в верхней панели

В QEMU (Software/GOP, 1920×1080) Alt+Shift меняет индикатор на RU,
а выбор в меню возвращает EN. Кадры RU и EN сняты в том же окне редактора;
язык меню в обоих случаях русский. [Проверка байтов](localization-packs.md#две-встроенные-раскладки-рабочего-стола).

![RU в верхней панели Orbita](media/qemu-keyboard-layout-ru.webp)
![EN в верхней панели Orbita](media/qemu-keyboard-layout-en.webp)

Меню раскладок с отметкой RU: фрагмент 480×245 из гостевого кадра
Software/GOP 1920×1080; редактор за меню сохраняет фокус.

![Меню выбора раскладки Orbita с отмеченной русской раскладкой](media/qemu-keyboard-layout-menu.webp)

### Замок над облаками

Программный вывод QEMU, 1920×1080: новый рисунок выбран в «Оформлении»,
рядом видна отдельная миниатюра.

![Настройки с замком над облаками](media/qemu-wallpaper-cloud-castle.webp)

### Восстановление обоев при другом разрешении

В QEMU q35/TCG, OVMF и Software/GOP на `5eeff4ad` выбрали
«Альпийское озеро» в 1920×1080, дождались сохранения 32-байтовой записи
и перезапустили гостя с тем же тестовым SATA-диском. Во втором запуске
виртуальная VGA с 2 МиБ не предлагала Full HD: GOP выбрал 832×624.
Без повторного ввода выбранный фон восстановился с новой обрезкой;
100% отсчётов в незакрытой области обоих кадров совпали с независимо
декодированным PNG в пределах порога проверки. Ни замер скорости,
ни проверка физического монитора сюда не входят.

Первый кадр уменьшен до 960×540; второй сохранён в исходном 832×624.
Воспроизведение: `python3 scripts/qemu-wallpaper-restart-resolutions.py EFI OVMF_CODE OVMF_VARS NEW_OUTPUT`
с обычной EFI из `cargo kernel --locked`, QEMU и ImageMagick на хосте.
Скрипт создаёт только новый одноразовый образ и сверяет хэши входов.

![Альпийское озеро после выбора в госте 1920×1080](media/qemu-wallpaper-restart-commit.webp)
![Тот же фон после загрузки гостя с GOP 832×624](media/qemu-wallpaper-restart-832.webp)

### Нативное окно приложения, запущенного через `bg`

QEMU q35/TCG, OVMF, Software/GOP 1920×1080, масштаб 1.0; ядро собрано с
`--features desktop-job-smoke` и автозапускает `bg /apps/orbit-note.orbpkg`
из образа `pack-all --ui-smoke`. Окно «Summit» строится по пакету `OV01`
(`layout.html`, `style.css`, `alpine.png`), которое приложение публикует
через `VIEW_SHOW`. QMP-клик по кнопке «+ 100 m» передаёт действие, и
`VIEW_TEXT` обновляет подпись с `0 m` на `100 m` без перезапуска. Кадр
снят QMP `screendump`, уменьшен до 1440×810 и сжат в JPEG.

![Нативное окно Summit с подписью 100 m](media/qemu-native-view.jpg)

### Нативный калькулятор в QEMU (`bg calculator`)

QEMU q35/TCG, OVMF, Software/GOP 1920×1080, `-device virtio-tablet-pci`,
`-fw_cfg opt/ovmf/XResolution/YResolution` 1920×1080; ядро собрано с
`--features desktop-calculator-smoke`, образ — `pack-all --ui-smoke`
(пакет `calculator.orbpkg`, Rust `std` + `orbita-sdk::view::View`).
Окно 360×420 строится по `apps/calculator/ui/layout.html` и
`style.css`: 28 узлов, 24 кнопки, строка описания, выражение, результат и
статус истории. Скрипт `scripts/qemu-native-calculator.py` кликами QMP
вводит `(3+4)*2=` (результат `14`), очищает, затем `0,1+0.2=`
(результат `0.3`) и нажимает «Копия»; в serial подтверждаются
`desktop: native window opened`,
`desktop: label updated result 14`,
`desktop: label updated result 0.3` и строка
`История 2/16 · скопировано: 0.3`. Кадр снят QMP `screendump`,
уменьшен до 1440×810 и сохранён в JPEG.

![Нативное окно калькулятора Orbita: 0,1+0.2 = 0.3 и статус скопировано](media/qemu-native-calculator.jpg)

### 16 декабря 2026 · Оформление, программы и часы

QEMU q35, WHPX, 4 vCPU, 512 МиБ, GOP 1920×1080, масштаб 1×,
программная растеризация на AP, virtio-tablet. Кадры целиком из QMP
`screendump`. В сборке `cargo kernel` с SSE2 проверены следующие действия.

- Ctrl+Space открывает [сетку](media/orb-launch.png). Кнопка справа от поля
  поиска переключает [список](media/orb-list.png).
- Из списка запущен пакет настроек, выбрана нижняя панель и несколько раз
  изменены обои. [Кадр с Alpine](media/orb-photowall.png) соответствует
  `wallpaper saved=alpine` в serial. При закрытии получен `settings exit=0`.
- После двух `help` четыре события wheel-up переместили терминал от
  приглашения к началу истории. В пакетном калькуляторе 7 × 6 дало 42.
  Пакеты about, files и monitor завершились с кодом 0. Монитор показал
  второе обновление без клика.
- На стандартной сборке UEFI тем же способом открыт
  [календарь над терминалом](media/orb-calendar.png). Перед этим через
  правую кнопку мыши запущен hello.sh, видны все три шага цикла.
  В отдельном прогоне выбрано открытие Alpine.png из меню рабочего стола.
  Программа «Изображения» показала размер 96×60 и завершилась с кодом 0.

Снимки не дают гарантии частоты кадров. В частности, на стандартном
soft-float таргете полный кадр с несколькими окнами занимал секунды.
На SSE2 в serial также были отдельные кадры дольше 100 мс.

## Перенос папки и фиксированное окно Калькулятора

Обычное ядро, чистый тестовый диск, QEMU q35 с WHPX, 4 vCPU и 512 МиБ
памяти. Экран 1920×1080, масштаб 1×, GOP, программная растеризация на
трёх AP, ввод через virtio-tablet. Оба PNG получены из полных кадров
QMP `screendump` в одном запуске
[`qemu-drag-drop.py`](../scripts/qemu-drag-drop.py).

[Проводник во время переноса](media/orbita-drag.png) показывает имя
захваченной папки и назначение у курсора. Уведомление справа относится
к предыдущему действию, когда `note.txt` перенесли в эту папку.
Сценарий сначала отменил перенос файла клавишей Esc, затем выполнил его,
перенёс папку на рабочий стол, вернул её в Проводник и снова перенёс на
стол. Перед запуском следующего приложения терминал проверил отсутствие
обоих прежних путей и прочитал `dragok` из `/home/user/box339e/note.txt`.

На [втором кадре](media/orbita-calculator-fixed.png) видны папка
`box339e` в точке сброса и результат 6 × 7 = 42. У окна Калькулятора
остались кнопки сворачивания и закрытия. После перетаскивания нижнего
правого угла и после двойного щелчка по заголовку проверенная область
302×330 пикселей осталась неизменной. Проводник, Калькулятор и Терминал
завершились с кодом 0, в журнале одна загрузка UEFI без паники.

## Изображения и галерея обоев · 22 декабря 2026

QEMU q35, WHPX, 4 vCPU, память 512 МиБ, Software/GOP с SSE2,
1920×1080, масштаб 100 %. Ввод мышью через virtio-tablet. Снимки получены
командой QMP `screendump`. При преобразовании PPM в PNG проверено
совпадение всех пикселей RGB всех семи кадров.

[Alpine.png](media/orbita-photo-hd.png) открыт двойным щелчком на рабочем
столе. В журнале есть `desktop: media image 1280x720`. Миниатюра на рабочем
столе остаётся маленькой. В папке «Изображения» Проводник показал
миниатюры [Globe.svg](media/orbita-image-svg.png) и
[Orbita.ico](media/orbita-image-ico.png). Двойной щелчок по ним открыл
просмотрщик с кадрами 720×720 и 64×64 соответственно. Все три процесса
`images` завершились с кодом 0.

В [Оформлении](media/orbita-wallpaper-gallery.png) три новых фона выбраны
мышью. Вне панелей и значков сверены 16 100 точек каждого рабочего стола
с исходными PNG. Для [Рассвета](media/orbita-wallpaper-dawn.png) точно
совпало 16 065 точек, для [Колец](media/orbita-wallpaper-orbit.png) и
[Лагуны](media/orbita-wallpaper-lagoon.png) по 16 063. В тестовом запуске
одна загрузка UEFI, ошибок процессов и паники ядра нет.

Между отпусканием кнопки на карточке и получением PPM с новым фоном
прошло 244, 254 и 214 мс при первом выборе соответственно. Немедленный
возврат к «Кольцам» и «Лагуне» занял 93 и 103 мс. Замер включает QMP,
запись и чтение полного кадра. Это отдельные наблюдения на хосте.

Итоговый кадр галереи получен в повторном прогоне с теми же параметрами
после исправления отсечения углов. В стандартном окне настроек 900×600
проверены все 16 карточек в тёмной и светлой темах. На сетке из 234 пикселей
внутри каждой угловой карточки обнаружено 195–220 различных цветов. Ранее
там отображалась однотонная заливка. После выбора «Лагуны» и светлой темы
в журнале появились `wallpaper saved=lagoon` и `appearance saved`.

## 22 декабря 2026 · приложения и Live

QEMU q35, WHPX, четыре виртуальных CPU, GOP 1920×1080, 1×. Для обычного
ядра использованы 512 МиБ, 16 пакетов и отдельный образ диска. Файлы PNG
получены из QMP screendump на этапе проверки интерфейса.

* [Браузер](media/orbita-browser-live.png) и [инспектор](media/orbita-inspector-live.png).
  В `scripts/qemu-sdk-browser.py --video --react` тестовый HTTP-сервер получил
  один запрос таблицы стилей за переход туда и обратно. После щелчка
  в ReactDOM 18 страница запросила `/counter` и открыла `/mounted-42`.
  Результат относится к контрольному сайту.
* [Плеер](media/orbita-player-live.png). В `scripts/qemu-media-ui.py --audio`
  сравнили кадры показа, паузы, перемотки и продолжения MP4 с H.264 и AAC.
  При возобновлении 132 024 из 137 216 отсчётов AC’97 превысили порог 64.
  Пик составил 2930. В первую секунду до открытия плеера пик был 441 из 32767.
  [Запись системного сигнала](media/orbita-startup.wav) содержит один канал
  стереовыхода, 48 кГц, без нормализации.
* [Компиляция в Live](media/orbita-live-compiler.png). У виртуальной машины
  768 МиБ, в Live работает один CPU. В `scripts/qemu-live-compiler.py`
  терминал запущен через Ctrl+Alt+T. Сверены три успешных выхода в ring 3
  и SHA-256 образов SATA, NVMe и USB до и после сеанса.

## 2026-12-22 · Терминал

[Поиск в выводе](media/orbita-terminal-find.png) в госте QEMU/WHPX
с четырьмя vCPU и 512 МиБ, Software/GOP, 1920×1080, масштаб 100%.
Снимок получен через QMP в `scripts/qemu-workspaces.py` и сохранён
в PNG без изменения пикселей.

В [Терминале](terminal.md) запрошены последние три команды.
Поиск `seed` находит два вхождения, Enter переносит выделение
к предыдущему. После Esc проверен возврат к незавершённой строке.
Комбинация Ctrl+U сохранила её на время выполнения `pwd`. После Ctrl+Y
стрелка → дополнила `se` до `seed`. После записи и правки в Редакторе
проверка `test` подтвердила точное содержимое `seedsaved`.
Терминал, Редактор, Проводник и Настройки получили разные PID,
все четыре процесса завершились с кодом 0.

## 22 декабря 2026 · USB, формы и видеоплеер

Кадры QEMU q35, GOP 1920×1080, масштаб 1×, четыре vCPU.

* [Ввод через хаб](media/orbita-usb-inventory.png) на TCG, 768 МиБ,
  i8042 выключен. `usb devices` показывает клавиатуру 6.1 и мышь 6.2.
  В прогонах TCG и WHPX мышь перетащила окно. После переподключения
  драйвер зарегистрировал новое событие движения.
* [Браузер](media/orbita-usb-forms.png) на WHPX, 512 МиБ, штатные пакеты.
  Сценарий `qemu-browser-forms.py` выбрал остановки, ночной поезд и дату
  с клавиатуры. Сервер получил `/plan?stops=yes&train=night&date=tomorrow&show=yes`.
  В `qemu-sdk-browser.py` также подтверждены ReactDOM, JSON через fetch, CSS
  и передача видео в плеер.
* [Видеоплеер](media/orbita-usb-player.png) на WHPX, 512 МиБ, AC’97.
  Обновлённый `qemu-media-ui.py --audio` проверил одиночный шаг в обе
  стороны, паузу по щелчку в области видео и перетаскивание ползунка.
  После возобновления 137 436 из 141 312 отсчётов превысили порог 64,
  пик составил 4230.
* [Повторная загрузка Live](media/orbita-usb-restart.png) на WHPX,
  768 МиБ. Проверяются переменные новой прошивки, единственная загрузка
  в каждом запуске, сохранённый файл и настройки, неизменность виртуальных
  дисков SATA и NVMe. Условия описаны в [инструкции](live-usb.md).

## Проверка исходников и сборка в QuickJS

22 декабря 2026 года, QEMU/WHPX, 4 vCPU, 512 МиБ, Software/GOP,
1920×1080, масштаб 1×. Оба кадра получены через QMP `screendump`
в одном запуске [qemu-web-ports.py](../scripts/qemu-web-ports.py) с `--sources`.

На [первом кадре](media/orbita-ports-sources.png) виден конец вывода
`ports verify all` с путями к закреплённым ревизиям. Перед проверкой
команда `ports source all` получила по HTTPS пять наборов из четырёх
файлов каждый. Они взяты из Node.js, Bun, Servo, V8 и Chromium.
В журнале гостя для загрузки и проверки совпадают
число файлов и суммарный объём — 20 файлов, 304 413 байт.

На [втором кадре](media/orbita-ports-node-libs.png) видны запуск
`ports build node-libs --offline` и результат `ports test node-libs`.
Из сохранённых исходников Node.js собраны три библиотеки для QuickJS —
`path`, `querystring` и `punycode`. Выражение
`require("querystring").parse("ok=42").ok` в `js --node-libs` вернуло
`42`. Все пять команд завершились с кодом 0. Нативные движки в этом
прогоне не собирались. [Состав наборов](ports-catalog.md) и
[границы сборки](web-ports.md).

## 23 декабря 2026 · Разметка поисковой страницы

Обычный выпуск Orbita с исправленным браузером, рендеринг Software/GOP
под QEMU WHPX, q35, 4 vCPU, 1024 МиБ, e1000, 1920×1080 при 100%.
В [контрольном примере](media/orbita-browser-fallback.png) HTML внутри
`noscript` даёт текст и ссылку. Enter открывает целевой адрес с двумя
параметрами. В [реальном ответе Google](media/orbita-browser-google-search.png)
видна русская ссылка для ручного продолжения. Получение результатов поиска
Google этот кадр не подтверждает. [Сценарии и проверенные переходы](sdk-browser.md#проверка-поисковых-страниц-23-декабря-2026-года).

## 23 декабря 2026 · Внешняя страница в окне Servo

[example.org](media/orbita-browser-servo-https.png) открыт по HTTPS из гостя.
QEMU WHPX, q35, 4 vCPU, 2560 МиБ, e1000, Software/GOP 1920×1080 при
100%, тёмная тема. В `scripts/qemu-browser-servo.py` использованы
`--servo-fixture --site example --site google --site youtube`.
После локальной страницы первое изменение кадра для example.org
зафиксировано спустя 8,1 с. Для ряда символов нет глифов. Google
и YouTube превысили срок исполнения. Ввод проверялся в отдельном
[интерактивном сценарии](browser-servo.md).

## 23 декабря 2026 · Перенос файлов и настройки подключения

Оба кадра получены через QMP из работающей Orbita, q35, WHPX, 4 vCPU,
1024 МиБ, e1000, Software/GOP 1920×1080 при 100%, тёмная тема.
Штатная поставка из 13 пакетов, чистый диск и отдельные переменные
OVMF для каждого запуска. В каждом журнале одна загрузка без паники.

- [Предпросмотр группы](media/orbita-drag-preview.png). Выбраны
  `readme.md` и `Alpine.png` с Ctrl. Захват сделан за изображение,
  указатель находится над папкой «Документы». После кадра перенос
  отменён клавишей Esc. Перенос с отпусканием проверяется отдельно.
- [Параметры сети](media/orbita-network-settings.png). Запущена
  `bg preferences network` из терминала. Вход в раздел показывает
  Ethernet, `eth-e1000`, `10.0.2.15/24` и шлюз `10.0.2.2`, сверенные
  с `dhcp bound ok` в serial. Терминал, Настройки и Браузер получили
  отдельные PID 8–10. Подключение Wi-Fi в этом прогоне недоступно.

### Панель браузера и стили значков

В следующей сессии WHPX с теми же параметрами `icons tinted` применён
до запуска [страницы оформления](media/orbita-icons-tinted.png).
Локальный HTTP-сервер получил GET. После F11 открыто меню
[«Вид»](media/orbita-panel-view.png) и указатель переведён на «Закладки».
Выделен только один пункт. Нажатие стрелки вверх при неподвижной
мыши переводит выбор к истории. Затем применены `theme light` и
`icons mono`. На [светлом рабочем столе](media/orbita-drag-light.png)
перед отпусканием кнопки показано перемещение `Alpine.png` в «Проекты».
Подтверждена загрузка всех 13 пакетов, вход UEFI один, паник нет.

### 23 декабря 2026 · Google в Servo из гостевой ОС

[Окно согласия Google](media/orbita-servo-google.png) отрисовано
неизменённым Servo 0.9.0 через WebRender и Mesa softpipe. Верхняя
часть окна помещается в область 320×240, масштаб 1×. Сохранены
байты PNG из `--output` через последовательный порт. Условия —
WHPX, 2 vCPU, 2048 МиБ ОЗУ, e1000, прямое обращение к
`https://www.google.com/` с проверкой TLS. На странице не выполняли
вход и не отправляли согласие. [Ход проверки и команда запуска](elf-graphics.md#экран-согласия-google).
### 23 декабря 2026 · размер окна и инспектор Servo

[Полное окно](media/orbita-browser-servo-max.png) и [инспектор DOM](media/orbita-browser-servo-inspector.png)
сняты в QEMU q35, WHPX, 4 vCPU, 2560 МиБ, e1000, GOP 1920×1080,
масштаб 100%, тёмная тема. Тест `--servo-fixture --resize` открыл страницу,
развернул окно, открыл и закрыл F12, затем вернул исходное окно. За все
переходы по одному запросу HTML, CSS и JS. Размеры из пяти ответов
JavaScript совпали с пикселями на экране. Все 18 маркеров есть, одна
загрузка, паник нет. [Замеры времени](browser-servo.md#повторная-проверка-в-развёрнутом-окне).

### 24 декабря 2026 · управление параметрами из терминала

[Терминал и монохромные значки](media/orbita-prefs-terminal.png).
QEMU q35, WHPX, 4 vCPU, 1024 МиБ, GOP 1920×1080 при 100%, 13 приложений.
В новом сеансе через Ctrl+Alt+T выбраны светлая тема, монохромные
значки, 23% громкости, смещение UTC +300 минут, размер указателя 38,
скрытые уведомления и обои «Лагуна». Ввод `prefs volume 101` дал
код 1. Повторный запрос громкости показал 23. Параметры открылись
как отдельное приложение. В журнале один вход UEFI, паник нет.

### 23 декабря 2026 · Google в действующем окне Servo

[Диалог Google](media/orbita-browser-servo-google.png) снят через QMP.
QEMU q35, WHPX, 4 vCPU, 2560 МиБ, GOP 1920×1080 при 100%, тёмная тема,
e1000. После локальной проверки переходов, кликов, ввода, отправки формы
и прокрутки в том же окне загружены example.org и www.google.com.
Ответ Google показал немецкий диалог за 28 с, согласие не отправляли.
У YouTube запросы WebDriver завершились по тайм-ауту. [Ход проверки](browser-servo.md).

### 23 декабря 2026 · Canvas в штатном движке браузера

[Страница Canvas](media/orbita-browser-canvas.png) снята на том же стенде
с 1536 МиБ. Сценарий `qemu-sdk-browser.py --parallel --canvas --history --fallback --react`
с ReactDOM проверил цвет двух областей на экране и запрос `/canvas-ok`
после чтения пикселя из JavaScript. В этом же запуске проверены
параллельная загрузка CSS и JS, порядок применения, резервная разметка
и история. Оба прогона завершились с кодом 0, по одной загрузке без паник.

### 24 декабря 2026 · окно Servo на широком экране

[Развёрнутое окно браузера](media/orbita-browser-servo-wide.png),
QEMU q35, WHPX, 4 vCPU, 2560 МиБ, e1000, GOP 3440×1440, масштаб 150%,
тёмная тема. При F11 кадр 1920×733 заполнил область 3440×1314.
Ограничение источника сохраняется, поэтому мелкие надписи немного
мягче. В сценарии `--servo-fixture --resize --resolution 3440x1440`
проверены пять состояний окна и инспектора при одной загрузке страницы.
[Размеры, методика и время](browser-servo.md#экран-34401440-при-150).

### 24 декабря 2026 · Первый экран YouTube в гостевом Servo

![Логотип и значки на странице YouTube](media/orbita-servo-youtube.png)

WHPX, 2 vCPU, 2048 МиБ, e1000, профиль Servo 0.9.0, Mesa softpipe,
headless 320×240, масштаб 100%. Исходный PNG выдал движок в Orbita
после обращения к публичному HTTPS-адресу. Проверены загрузка и
отрисовка начала страницы. Видео и звук YouTube требуют отдельной
проверки. [Команда и данные измерения](elf-graphics.md#youtube-первый-кадр-публичной-страницы).

### 24 декабря 2026 · Выбор движка, сайты и ролик в окне

| Меню браузера | YouTube по HTTPS | WebM и звук |
| --- | --- | --- |
| ![Варианты движка](media/orbita-browser-engines.png) | ![Страница YouTube в госте](media/orbita-browser-servo-youtube.png) | ![Ролик в Servo](media/orbita-browser-servo-webm.png) |

WHPX, Q35, 4 vCPU, 2560 МиБ, e1000, GOP 1920×1080, 100%, тёмная тема,
русский язык. В первом запуске выбран Servo, затем проверены форма,
прокрутка и три перехода на внешние сайты. На кадре YouTube часть текста
диалога не появилась. Во втором запуске добавлена AC’97, для контрольного
ролика WebM с локального HTTP-сервера получены декодированный кадр,
продвижение времени с 539 до 2027 мс и пять контрольных частот на выходе
карты. Эти измерения относятся только к локальному ролику. [Подробности
и ограничения](browser-servo.md).

### Servo · два кадра WebM

![Кадр WebM из гостевого Servo](media/orbita-servo-webm.png)

24 декабря 2026 года, WHPX, 2 vCPU, 2048 МиБ. `servo-webm` открыл
локальную HTML-страницу в Servo с программным выводом Mesa.
Проигрыватель декодировал ролик VP8 160×90 и масштабировал его до 320×180
в области 320×240. Этот PNG получен через WebDriver на отметке 1014 мс
и сохранён в исходном размере. Первый PNG на 505 мс отличается.
Кадры проверены в госте и скриптом на хосте. Звук в этом тесте выключен.

### 24 декабря 2026 · Статья до получения отложенного JavaScript

![Текст и стили в первом кадре](media/orbita-first-article.png)

WHPX, Q35, 4 vCPU, 1536 МиБ, e1000, UEFI GOP 1920×1080,
100%, тёмная тема и русский язык. Первый запрос локальной страницы
в `scripts/qemu-browser-paint.py --require-early`. На снимке уже
различимы текст и фон. После загрузки скрипта карточка меняет цвет,
ссылка получает новый адрес. [Проверка и время](sdk-browser.md#первое-отображение-статьи).

### 26 декабря 2026 · Windows PE32+ в Orbita

![Результат запуска hello.exe](media/qemu-compat-windows-result.png)

QEMU q35, TCG, 4 vCPU, 768 МиБ, UEFI GOP 1920×1080, масштаб 100%.
Сценарий `scripts/qemu-compat.py` выполнил `hello.elf` и `hello.exe` из
проверенного набора. На кадре показана итоговая карточка Windows PE32+
с кодом 27 и выводом `Hello from Windows`. В том же запуске Linux ELF
вернул `Hello from Linux`, маркер проверки — `COMPAT_ELF_PE_CONSOLE_PASS`.
