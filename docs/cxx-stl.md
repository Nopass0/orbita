# C++17: freestanding STL-подмножество

Это не порт libstdc++ или libc++. Заголовки в `sdk/cxx/include` реализуют
небольшой переносимый слой C++17, который компилируется с
`-ffreestanding -fno-exceptions -fno-rtti` и линкуется с
[C SDK](ports-c.md). Обычный C++-пакет Orbita собирается через
`pack-port`; сборщик добавляет `sdk/cxx/include` к путям заголовков и
компилирует `sdk/cxx/src/new.cc`.

## Что входит в срез

| Заголовок | Содержимое |
|---|---|
| `<new>` | `operator new`/`delete`, массивы, `nothrow`, placement new, `std::nothrow_t`, `std::bad_alloc` |
| `<type_traits>` | `integral_constant`, `true_type`/`false_type`, `is_same`, `is_integral`, `is_floating_point`, `is_arithmetic`, `is_fundamental`, `is_class`, `is_enum`, `is_trivially_copyable`, `is_base_of`, `enable_if`, `conditional`, `decay`, `remove_*`, `add_*`, `is_*_reference`, `_v`-переменные |
| `<utility>` | `move`, `forward`, `swap`, `pair`, `make_pair`, `declval`, `exchange` |
| `<initializer_list>` | `std::initializer_list` с `begin`/`end`/`size` |
| `<vector>` | `push_back`, `emplace_back`, `pop_back`, `resize`, `reserve`, `shrink_to_fit`, `assign`, `clear`, итераторы, `operator[]`, `at`, `front`/`back`, копирование/перемещение, `==`/`!=` |
| `<string>` | строки из `char`: конструкторы, `append`, `operator+=`, `push_back`, `find`, `substr`, `compare`, `c_str`, `data`, `operator+`, сравнения |
| `<array>` | `std::array<T, N>`, `fill`, итераторы, `at`, сравнение |
| `<memory>` | `unique_ptr`, `default_delete`, `make_unique`, `addressof`, `swap` |
| `<algorithm>` | `min`/`max`, `find`, `find_if`, `count`, `count_if`, `copy`, `copy_n`, `fill`, `equal`, `for_each`, `reverse`, `sort`, `min_element`, `max_element`, `lower_bound`, `binary_search` |
| `<cstddef>`, `<cstdint>` | стандартные целочисленные типы и `std::size_t` |

```mermaid
flowchart LR
    App[C++17 package] --> STL[sdk/cxx/include]
    STL --> New[sdk/cxx/src/new.cc]
    New --> C[Orbita C SDK malloc/free]
    C --> ABI[Orbita syscalls]
    App --> C
```

## Ограничения

- Исключения и RTTI выключены сборкой. `vector::at` и выход за границы
  вызывают `abort()`, а не `std::out_of_range`; переполнение `new`
  завершает процесс через `abort()`, если не запрошена `nothrow`-форма.
- Нет потоков, локалей, `iostream`/`fstream`, `chrono`, `map`,
  `unordered_map`, `shared_ptr`, `variant`, `optional` и полного набора
  алгоритмов. Строки работают с `char`, не с `std::wstring`.
- `sort` — вставками: предсказуемо, без аллокаций и достаточно для
  небольших массивов конфигурации/запуска; это не замена интросортировке
  для больших наборов.
- `unique_ptr` не поддерживает массивы и пользовательские deleter-объекты
  с состоянием (только `default_delete`).
- Заголовки используют C-имена (`malloc`, `free`, `memcpy`, `abort`) из
  `sdk/c/include`; это осознанная граница с [C SDK](ports-c.md).

## Проверки

`tests/ports/cxx-stl-probe.h` входит в гостевую C++-фикстуру и проверяет
вектор (рост, перемещение, копирование, сортировку), строку, `array`,
`unique_ptr`, `pair` и type traits. `tests/ports/cxx-stl-host.cc` запускает
тот же probe на хосте с `scripts/check-cxx-stl.sh`. Гостевой пакет
собирается и линкуется полным набором `sdk/c/sources.txt` и
`sdk/cxx/src/new.cc`; это подтверждает компоновку, но не заменяет живой
QEMU-прогон.

## Дальше

1. `map`/`unordered_map` и `shared_ptr` с явным подсчётом ссылок.
2. `optional`, `variant`, `tuple`, `function`.
3. `iostream`-подобный поток только после появления буферизованного
   файлового слоя; сейчас `FILE` из C SDK остаётся основным API.
4. Алгоритмы без аллокаций: introsort/merge для больших массивов,
   `stable_sort` и компараторы с проекциями.
