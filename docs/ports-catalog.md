# Каталог исходных проектов

В терминале Orbita пакет `browser` умеет проверять версии upstream и
загружать небольшие документы для оценки портирования.

```sh
ports list
ports check all
jobs
ports --wait get node
cat /home/user/ports/node/snapshot.txt
cat /home/user/ports/node/BUILDING.md
```

`list` работает без сети. На рабочем столе `check` и `get` запускают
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

Команды `check` и `get` не скачивают целые деревья исходников и не
запускают полученный код. Для двух JS-библиотек Node.js есть отдельная
[сборка из исходников](web-ports.md) через `ports build node-libs`.
Для нативного запуска каждого проекта ещё требуется портирование.
