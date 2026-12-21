# Оконный SDK Orbita

[Шаблон приложения](../sdk/ui-template/src/main.rs) задаёт окно, действия и
состояние в Rust. [Разметка](../sdk/ui-template/ui/layout.html) и
[стили](../sdk/ui-template/ui/style.css) лежат рядом с программой.
В корне репозитория можно создать пакет с новым именем.

```sh
cargo run --release -p orbita-build -- new-ui summit
cargo run --release -p orbita-build -- pack-all
```

После загрузки образа выполните `bg summit` в терминале Orbita.

## Счётчик с двумя кнопками

В `ui/layout.html` каждый элемент занимает свою строку. Кнопка с
`data-action` передаёт зарегистрированное имя. Без этого атрибута
используется `id`.

```html
<h1 id="count">0</h1>
<row id="controls">
  <button id="more" data-action="add" accesskey="+" data-en="Add">Добавить</button>
  <button id="reset" accesskey="r" data-en="Reset">Сбросить</button>
</row>
```

В `ui/style.css` правила применяются в порядке записи. Цвета
`var(--…)` следуют теме рабочего стола.

```css
:root { padding: 20px; gap: 12px; background: var(--surface-base); }
h1 { height: 50px; font-size: 32px; color: var(--ink); }
#controls { gap: 8px; }
button { height: 36px; border-radius: 10px; color: var(--ink); background: var(--surface-sunken); }
#more { flex-grow: 2; background: var(--accent); color: var(--on-accent); }
```

В `src/main.rs` обработчик получает тип Rust, связанный с действием.
Значения перечисления остаются в процессе. Список доступных действий
задаёт приложение.

```rust
use orbita_sdk::view::Event;

#[derive(Clone, Copy)]
enum Action { Add, Reset }

fn main() {
    let mut count = 0_u32;
    let result = orbita_sdk::window!("Counter")
        .bindings(&[("add", Action::Add), ("reset", Action::Reset)])
        .run(|event, ui| {
            match event {
                Event::Mount | Event::Timer => {}
                Event::Action(Action::Add) => count = count.saturating_add(1),
                Event::Action(Action::Reset) => count = 0,
            }
            ui.text("count", count.to_string());
        });
    if let Err(error) = result {
        eprintln!("Counter failed with {error:?}");
    }
}
```

## Ввод и обновление

- `window!` включает файлы из `ui/` пакета при сборке.
  `Window::new(title, html, css)` принимает явные ресурсы.
  Пример выбора разметки и PNG в зависимости от результата декодирования
  есть в [Изображениях](../apps/images/src/main.rs).
- `.actions(&["save", "close"])` возвращает имена в `Event::Action`.
  `.bindings(...)` возвращает выбранное значение типа `Copy`.
  `onclick="add()"` также допустим для зарегистрированного `add`.
  Выражения, аргументы и произвольный код в HTML запрещены.
- `Event::Mount` приходит один раз после открытия окна. Вызов
  `ui.timer(1000)` подключает `Event::Timer` раз в секунду. Верхняя
  граница интервала составляет 60 секунд. Клики сохраняют текущий срок.
  Пропущенные тики объединяются. `ui.timer(0)` отключает таймер.
  [Монитор](../apps/monitor/src/main.rs) использует этот режим на паузе.
- `ui.text(id, value)` заменяет подпись элемента или кнопки.
  В пределах события побеждает последнее значение. SDK сравнивает его
  с последней принятой подписью. Идентичные значения пропускаются.
  Для значений, заданных приложением, перевод тоже задаёт приложение.
- Закрытие окна завершает `run` с `Ok(())`. При вызове `ui.close()`
  из обработчика цикл завершается без отправки оставшихся изменений.
  Вернитесь из `main`, чтобы завершить процесс и освободить окно.
- `ViewError::Unavailable` означает отказ при открытии. Например, при
  консольном запуске [Калькулятор](../apps/calculator/src/gui.rs) переходит
  к прежнему сценарию. `InvalidLabel` означает нарушение лимитов SDK.
  `Rejected` означает, что ядро отклонило пакет изменений.

```mermaid
sequenceDiagram
    participant App as Приложение
    participant SDK as Window
    participant OS as Рабочий стол
    App->>SDK: run с обработчиком
    SDK->>OS: VIEW_SHOW с ресурсами OV01
    SDK->>App: Mount
    loop До закрытия
        App->>SDK: ui.text, ui.timer
        opt Есть изменения
            SDK->>OS: VIEW_PATCH с одной группой OP01
        end
        SDK->>OS: VIEW_WAIT до события или срока
        OS-->>SDK: Действие, таймер или закрытие
        SDK-->>App: Событие или возврат из run
    end
```

## Пределы протокола

`OV01` допускает до 512 КиБ на всё окно. Заголовок занимает до 96 байт.
На каждый из файлов HTML и CSS выделено до 8192 байт, на элемент текста
до 256 байт UTF-8. Разрешены до 32 элементов, 32 действий и восьми
именованных RGB PNG до 512×512. ID состоят из латинских букв, цифр,
`-` и `_`, имена действий дополнительно допускают точку. Предел имени
составляет 48 байт. Один `OP01` содержит от одной до 32 пар ID и значения.
Пакет проверяется целиком. Его формат после четырёх байт `OP01` —
чередующиеся поля ID и текста с префиксом длины `u32 LE` в байтах.

При правке установленных ресурсов сохраняйте ID исходных подписей
и кнопок. Для скрытия используйте `display: none`. Статические подписи
принимают `data-en` последним атрибутом. Поддерживаются отдельные
символы, `Enter` и `Backspace` в `accesskey`. Tab и Shift+Tab меняют
фокус, Enter или пробел нажимают выбранную кнопку. Длинные окна
прокручиваются колесом и клавишами PageUp/PageDown.

Для шести штатных графических пакетов пользовательские настройки
доступны через `ui edit <имя>` и `ui reset <имя>`. Для произвольного
нового пакета шаблон использует встроенные ресурсы. При первой публикации
проверенной сцены под новым именем рабочий стол регистрирует её в
`/system/ui/apps/<имя>`. Существующая пара используется только при
совпадении с ресурсами пакета. Оболочка имеет
[свою схему](shell-design.md). Подробный [справочник HTML и CSS](ui-layout.md)
описывает доступные атрибуты и переменные темы.
