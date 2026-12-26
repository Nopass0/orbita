# Android WebView в Orbita

У приложения может быть один видимый `WebView` на экране Activity.
При вызове `loadUrl` система показывает адрес и идентификатор приложения.
Сайт не получает запрос, пока пользователь не подтвердит действие.
Для этого APK требуется объявление `android.permission.INTERNET`.
Нажатие **Отмена** возвращает на предыдущий экран.

## Два независимых прогона

| QRMan, внешний адрес | Open Web, локальная страница | Ответ Android |
| --- | --- | --- |
| [![Адрес QRMan](media/orbita-dec26-69-apk-qrman.webp)](media/orbita-dec26-69-apk-qrman.webp) | [![Страница в мобильном приложении](media/orbita-dec26-69-apk-web-surface.webp)](media/orbita-dec26-69-apk-web-surface.webp) | [![Сообщение Activity](media/orbita-dec26-69-apk-web-callback.webp)](media/orbita-dec26-69-apk-web-callback.webp) |

**QRMan 1.0**. Оригинал [app-release.apk](https://github.com/bramaudi/small-apk/releases/tag/v1.0)
весит 17 451 байт, SHA-256
`b2ea6b08a6778e2f74d88e5c608bfadac3bd02e7a2c32e2d599d4fe45c68ca02`.
Android ApkVerifier и Orbita опознали один сертификат APK v2 с SHA-256
`c872bf96d24b294023be1a03758269304dc59958f691a65bcd7931f027e37ebb`.
Сторонний APK в репозиторий не включён.

В сборке 69g на Orbita Phone 26 декабря 2026 года гостевой браузер скачал
неизменённый файл с временного сервера. Система установила пакет
`id.my.bramaudi.smallapk`. Код `MainActivity.onCreate` вызвал `loadUrl`
с адресом `https://qrman.vercel.app/`. Проверена отмена запроса,
`X86_64_APK_QRMAN_WEBVIEW_DECLINED_PASS`. Внешний домен при отдельной
проверке недоступен из среды сборки (HTTP 403). Работу сайта и сканирование
QR-кодов этот прогон не подтверждает.

**Open Web**. В отдельном госте приложение
[WebActivity](../crates/orbita-apk/tests/web/WebActivity.java)
получило [согласие на локальный адрес](media/orbita-dec26-69-apk-web-consent.webp).
Сервер зафиксировал три GET в порядке `/web.apk`, `/index.html`, `/answer`.
Сценарий использовал `sessionStorage`, `fetch` и `alert`.
[Код Android](../crates/orbita-apk/tests/web/BrowserClient.java) добавил
к ответу «Связь установлена» префикс «Android · », показал `Toast`
и вызвал `JsResult.confirm`. Префикс виден в последнем кадре. Получен
`X86_64_APK_WEBVIEW_SCRIPT_PASS`.

## Пределы доступа

- [DEX](../crates/orbita-apk/src/dex/web.rs) связывает точные сигнатуры
  `WebView`, `WebSettings`, `WebChromeClient` и `JsResult`. Разрешён
  один прямой подкласс `WebChromeClient` с проверенным конструктором.
  При вызове `onJsAlert` обработчик работает с копией состояния. Наружу
  может выйти только текстовое сообщение внутри текущей Activity.
- [Панель установки](../crates/orbita-ui/src/apps/packages/android/web.rs)
  удерживает адрес сайта за границами содержимого и сверяет версию APK.
  Возврат назад, блокировка сеанса, изменение файла или закрытие окна
  останавливают запросы и освобождают контекст.
- [Встроенная страница](../crates/orbita-ui/src/apps/browser/webview.rs)
  использует отдельные временные хранилища. Скрипты и хранилища выключены
  по умолчанию. Допустим один согласованный origin, без истории системного
  браузера, открытия внешних окон и установки файлов.
- `setAllowFileAccess(true)` не даёт доступа к файлам. Обработчики выбора
  файла проверяются, но не вызываются. Отсутствуют камера, файловый обмен,
  `addJavascriptInterface` и произвольные схемы URI. Подсказки старого
  AppCache и режима прокрутки не меняют системную политику. Это ограниченный
  профиль HTML и JavaScript браузера Orbita.

## Воспроизведение

В [сценарии](../scripts/qemu-apk-webview.py) каждый гость получает свой
временный диск, QEMU x86-64, два vCPU, экран 480×1040. Первому нужен свободный
локальный порт 8964. Для второго потребуется JDK 17+ и либо `--download`,
либо ранее сохранённые оригиналы `--apk /путь/app-release.apk` и
`--apksig /путь/apksig-8.8.2.jar`.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-webview.py --out target/proof-webview \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
python3 -B scripts/qemu-apk-webview.py --qrman --download --out target/proof-qrman \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
cargo test --locked -p orbita-apk --features storage webview
cargo test --locked -p orbita-ui webview
```

Пересобрать локальную Activity можно с временным ключом через
`scripts/build-android-example.py --tools /path/to/android-tools --web --out target/Web.apk`.
