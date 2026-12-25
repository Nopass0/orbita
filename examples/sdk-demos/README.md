# Примеры оконного SDK

Здесь хранятся четыре небольших примера для тестов SDK. В штатной сборке
`pack-all` их нет. Для повседневной работы используйте полноценные приложения.

| Пример | Что проверяет | Команда рабочего стола |
| --- | --- | --- |
| [files](files) | Список каталога и открытие пути | `bg explorer /home/user` |
| [settings](settings) | Изменение параметров | `bg preferences appearance` |
| [monitor](monitor) | Таймер и обновление подписей | `bg preferences display` |
| [about](about) | Встроенная картинка и текст | `bg preferences about` |

Запускайте проверки из корня репозитория.

```sh
cargo test --manifest-path examples/sdk-demos/monitor/Cargo.toml --locked
cargo run --release -p orbita-build -- pack-all --ui-smoke
```

Специальные профили `--ui-smoke` и `--load-smoke` добавляют эти примеры
в тестовый образ. Установленный рабочий стол их не требует.
