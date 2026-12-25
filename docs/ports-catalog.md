# Каталог исходных проектов

Для установки исполняемых выпусков есть отдельный
[каталог ELF](elf-runtime.md). Команда `ports runtimes` показывает его
содержимое. Команда `ports build tcc` запускает в госте сборку TinyCC.

В терминале Orbita пакет `browser` умеет проверять версии upstream,
сохранять документацию и загружать выбранные компоненты из официальных
репозиториев.

```sh
ports list
ports check all
jobs
ports --wait get node
cat /home/user/ports/node/snapshot.txt
cat /home/user/ports/node/BUILDING.md
ports --wait source node
ports verify node
ports --wait get zed
ports --wait source zed
ports verify zed
cat /home/user/ports/node/source/active.txt
ports --wait build node-libs --offline
ports test node-libs
```

`list` и `verify` работают без сети. На рабочем столе `check`, `get`,
`source` и `build` запускают
фоновый процесс. Для последовательного сценария используйте `ports --wait`
или прямой вызов `run browser --ports` перед именем операции.
Для `check` можно опустить `all` или указать
один проект из таблицы. Для `get` укажите имя или `all` явно. Ошибка
отдельного проекта не прерывает остальные проверки и даёт ненулевой
код выхода. В Orbita файлы находятся в `/home/user/ports/<имя>/`,
на хосте в `target/ports/<имя>/` относительно текущего каталога.

| Имя | Источник номера версии в ветке main | Дополнительный файл для get |
| --- | --- | --- |
| `node` | [Node.js, node_version.h](https://raw.githubusercontent.com/nodejs/node/main/src/node_version.h) | [BUILDING.md](https://raw.githubusercontent.com/nodejs/node/main/BUILDING.md) |
| `bun` | [Bun, package.json](https://raw.githubusercontent.com/oven-sh/bun/main/package.json) | [LICENSE.md](https://raw.githubusercontent.com/oven-sh/bun/main/LICENSE.md) |
| `servo` | [Servo, Cargo.toml](https://raw.githubusercontent.com/servo/servo/main/Cargo.toml) | [LICENSE](https://raw.githubusercontent.com/servo/servo/main/LICENSE) |
| `v8` | [V8, v8-version.h](https://raw.githubusercontent.com/v8/v8/main/include/v8-version.h) | [LICENSE](https://raw.githubusercontent.com/v8/v8/main/LICENSE) |
| `zed` | [Zed, манифест редактора](https://raw.githubusercontent.com/zed-industries/zed/main/crates/zed/Cargo.toml) | [Версия Rust](https://raw.githubusercontent.com/zed-industries/zed/main/rust-toolchain.toml) |
| `chromium` | [Chromium, VERSION](https://raw.githubusercontent.com/chromium/chromium/main/chrome/VERSION) | [LICENSE](https://raw.githubusercontent.com/chromium/chromium/main/LICENSE) |

`check` записывает в `check.txt` числовую версию ветки разработки,
URL, размер и SHA-256 файла версии. Значение может опережать стабильный
выпуск. `get` повторяет запрос и сохраняет оба оригинальных текста
и `snapshot.txt` с адресами, размерами и SHA-256. Эти суммы позволяют
сверить локальные копии. Они вычислены клиентом, подпись издателя
отдельно не проверяется. Запросы идут последовательно и могут попасть
на разные коммиты ветки. Повторное получение заменяет одноимённые файлы.

Клиент использует HTTPS с проверкой сертификата и имени сервера.
Нужны работающие DNS, часы и источник случайных чисел гостя.
Принимаются прямые ответы HTTP 200 из таблицы, обычный текст UTF-8 до
96 КиБ на файл. При временном обрыве или тайм-ауте клиент повторяет
GET один раз. Для смены формата манифеста может понадобиться обновить
[разбор версии](../apps/browser/src/ports.rs).

## Версии компонентов

`ports --wait source all` запрашивает 20 файлов, всего 304 413 байт
в закреплённых ревизиях. `ports verify all` перечитывает локальные
наборы и проверяет их содержимое. Для одной цели укажите имя проекта
вместо `all`. Команда `ports list` показывает полные ревизии и пути.

| Снимок | Что загружается | Байт |
| --- | --- | ---: |
| [Node.js](https://github.com/nodejs/node/tree/df1bc0270d54f554ff79842dd2301271151f05f5/lib) | `lib/path.js`, `lib/punycode.js`, `lib/querystring.js` и `lib/internal/querystring.js` | 87 351 |
| [Bun](https://github.com/oven-sh/bun/tree/17e422faab768e31eebbcbdb6902a9cf4fbd71c2/src/js/node) | `path.ts`, `util.ts` и `querystring.ts` из `src/js/node`, `LICENSE.md` | 67 755 |
| [Servo](https://github.com/servo/servo/tree/875075355c13ed501ee9018ed0ba992d526addb6/components/servo) | `lib.rs`, `webview.rs` и `Cargo.toml` из `components/servo`, `LICENSE` | 86 524 |
| [V8](https://github.com/v8/v8/tree/0811b5a8edf89deb60ec03e29784b35c605d9a52) | `src/base/strings.cc`, `src/base/strings.h`, `include/v8.h` и `LICENSE` | 9 248 |
| [Zed 1.33.0](https://github.com/zed-industries/zed/tree/3b41dc26161f439597e42a189131869c46775d8c) | `crates/zed/Cargo.toml`, `crates/zed/src/main.rs`, `rust-toolchain.toml`, `LICENSE-GPL` | 137 095 |
| [Chromium](https://github.com/chromium/chromium/tree/9a452273828e08511997164d9b4d875656e808c2/base/strings) | `string_util.cc`, `string_util.h` и `string_split.cc` из `base/strings`, `LICENSE` | 53 535 |

Команда `ports source node <коммит>` принимает 40 шестнадцатеричных
знаков. Так же можно выбрать ревизию любого другого проекта из таблицы.
Список файлов остаётся фиксированным. Проверенная копия заданной в
каталоге ревизии используется повторно без загрузки.

Каталог `/home/user/ports/<имя>/source/<коммит>/` сохраняет относительные
пути. В `manifest.txt` первая строка содержит репозиторий и коммит через `@`,
далее следуют SHA-256, два пробела и путь каждого файла. После сохранения
и повторной проверки в `source/active.txt` записываются коммит и SHA-256
манифеста. Для штатной версии этот хеш сверяется со значением в
[каталоге браузера](../apps/browser/src/ports/source.rs). Для пользовательской
ревизии сумма вычисляется при загрузке и защищает от случайного повреждения.
Она не подтверждает авторство. Загрузка не исполняет полученные файлы.

У Node.js доступна [сборка трёх JS-библиотек](web-ports.md). Остальные
компоненты можно изучать как исходные тексты. Для полной сборки
шести проектов нужны исходные деревья, зависимости и портирование под Orbita.
[Проверенные исполняемые выпуски](elf-runtime.md) устанавливаются через
`ports install`, отдельно от каталога исходников.
