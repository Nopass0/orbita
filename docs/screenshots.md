# Галерея Orbita OS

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
