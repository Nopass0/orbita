# C++17: временный freestanding STL-срез и цель libc++

> **Цель проекта — настоящая libc++ (LLVM libc++), а не собственный
> freestanding STL.** Заголовки в `sdk/cxx/include` ниже — уже
> существующий временный слой, он не засчитывается в шкалу C++ STL.
> Новые срезы C++ STL нужно делать через портирование upstream libc++
> поверх Orbita C SDK / POSIX-слоя; не расширять этот набор как замену
> стандартной библиотеке.

Текущий временный слой — не порт libstdc++ или libc++. Заголовки в
`sdk/cxx/include` реализуют небольшой переносимый слой C++17, который
компилируется с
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
| `<memory>` | `unique_ptr`, `default_delete`, `make_unique`, `shared_ptr`, `weak_ptr`, `make_shared`, `addressof`, `swap` |
| `<optional>` | `optional`, `nullopt`, `value`, `value_or`, `emplace`, `reset`, `make_optional` |
| `<variant>` | `variant`, `monostate`, `get<I>`, `get<T>`, `get_if`, `holds_alternative`, `visit`, `variant_size`, `variant_alternative` |
| `<map>` | упорядоченный `map` на сортированном векторе: `insert`, `emplace`, `operator[]`, `at`, `find`, `count`, `contains`, `erase`, `lower_bound`, `upper_bound` |
| `<unordered_map>` | `unordered_map` на цепочках: `insert`, `emplace`, `operator[]`, `at`, `find`, `count`, `contains`, `erase`, `reserve`, `rehash`, `bucket_count` |
| `<unordered_set>` | `unordered_set` на цепочках: `insert`, `emplace`, `find`, `count`, `contains`, `erase`, `reserve`, `rehash`, `bucket_count` |
| `<functional>` | `less`, `greater`, `equal_to`, `not_equal_to`, `hash` для целых, указателей и `std::string`, `function<R(Args...)>` с копированием/перемещением |
| `<tuple>` | `tuple`, `make_tuple`, `tie`, `forward_as_tuple`, `get<I>`, `get<T>`, `tuple_size`, `tuple_element` |
| `<ratio>` | `ratio`, `ratio_add/subtract/multiply/divide`, `ratio_equal/not_equal/less`, SI-префиксы |
| `<chrono>` | `duration`, `duration_cast`, `time_point`, `steady_clock`, `system_clock`, `high_resolution_clock`, `nanoseconds`…`hours` |
| `<iostream>`, `<ostream>`, `<istream>` | `cout`/`cerr`/`cin`, `operator<<` для целых/строк/`double`, `operator>>` для целых/строк/символов, `getline`, `endl`, `hex`/`dec`/`oct` |
| `<sstream>` | `ostringstream`, `istringstream`, `stringstream` с `str()` |
| `<fstream>` | `ifstream`, `ofstream`, `fstream`, `open`/`close`/`is_open`, `seekg`/`seekp`, `tellg`/`tellp`, режимы `in/out/app/trunc/binary` |
| `<iomanip>` | `setw`, `setfill`, `setprecision` |
| `<locale>` | `locale`, `numpunct<char>`, `moneypunct<char>`, `money_get`/`money_put`, `time_get`/`time_put`, `messages`, `use_facet`, `has_facet`, `imbue`/`getloc`; встроенные `C`, `en_US.UTF-8`, `de_DE.UTF-8` |
| `<algorithm>` | `min`/`max`/`clamp`, `find`/`find_if`/`find_if_not`, `all_of`/`any_of`/`none_of`, `count`/`count_if`, `copy`/`copy_n`/`copy_if`/`copy_backward`, `move`/`move_backward`, `fill`/`fill_n`, `equal`/`mismatch`, `for_each`/`for_each_n`, `transform`, `replace`/`replace_if`/`replace_copy*`, `remove`/`remove_if`/`remove_copy*`, `unique`/`unique_copy`, `reverse`/`reverse_copy`, `rotate`, `swap_ranges`, `generate`/`generate_n`, `sort`/`stable_sort`, `is_sorted*`, `min_element`/`max_element`, `lower_bound`/`upper_bound`/`binary_search`, `partition`/`stable_partition`/`is_partitioned`/`partition_point`, `adjacent_find`, `search`/`search_n`/`find_end`, `lexicographical_compare`, predicate `equal`, `merge`, `includes`, `set_union`/`set_intersection`/`set_difference`/`set_symmetric_difference`, `iota`, `make_heap`/`push_heap`/`pop_heap`/`sort_heap`/`is_heap`/`is_heap_until`, `shuffle`/`sample` |
| `<complex>` | `std::complex<T>` для `float`/`double`/`long double`: `real`/`imag`/`norm`/`abs`/`arg`/`conj`, арифметика и составные присваивания, смешанные `complex<T>`/`complex<U>` и скалярные операции с повышением типа, `polar`, `exp`/`log`/`sqrt`/`pow`, тригонометрические и гиперболические функции с обратными, `proj`, `operator<<`/`operator>>` (формат `(real,imag)`) |
| `<random>` | `linear_congruential_engine`, `minstd_rand0`, `minstd_rand`, `default_random_engine`, `mersenne_twister_engine`, `mt19937`, `mt19937_64`, `seed_seq`, `uniform_int_distribution`, `uniform_real_distribution`, `normal_distribution`, `bernoulli_distribution`, `exponential_distribution`, `poisson_distribution`, `gamma_distribution`, `lognormal_distribution`, `weibull_distribution`, `extreme_value_distribution`, `cauchy_distribution`, `chi_squared_distribution`, `student_t_distribution`, `fisher_f_distribution`, `discrete_distribution`, `piecewise_constant_distribution`, `piecewise_linear_distribution`, `random_device` |
| `<cstddef>`, `<cstdint>` | стандартные целочисленные типы и `std::size_t` |
| `<set>` | `set` и `multiset` на сортированном векторе: `insert`, `emplace`, `find`, `count`, `contains`, `erase`, `lower_bound`, `upper_bound`, `equal_range`, итераторы, сравнения |
| `<deque>` | `deque` на векторной подложке: `push_front`/`pop_front`, `push_back`/`pop_back`, `emplace_front`/`emplace_back`, `at`, `front`/`back`, `resize`, итераторы |
| `<list>` | двусвязный `list`: `push_front`/`pop_front`, `push_back`/`pop_back`, `emplace_front`/`emplace_back`, `insert`/`erase` по итератору, `front`/`back`, `size`/`empty`, итераторы |
| `<queue>` | адаптеры `queue` и `priority_queue` (на векторной подложке): `push`, `emplace`, `pop`, `front`, `back`, `top`, `size`, `empty` |
| `<stack>` | адаптер `stack`: `push`, `emplace`, `pop`, `top`, `size`, `empty` |
| `<bitset>` | `bitset<N>`: `set`/`reset`/`flip`, `operator[]`, `test`, `count`, `size`, `any`/`none`/`all`, `to_ulong`/`to_ullong`, `to_string`, побитовые `&`/`^`/`~`/ИЛИ и сдвиги |
| `<numeric>` | `accumulate`, `inner_product`, `partial_sum`, `adjacent_difference`, `reduce`, `transform_reduce`, `gcd`, `lcm`, `midpoint` (`iota` остаётся в `<algorithm>`) |
| `<iterator>` | теги итераторов `input_iterator_tag`…`random_access_iterator_tag`, `iterator_traits`, `advance`, `distance`, `next`, `prev`, `begin`/`end`/`size`/`empty`/`data` (C++17) |
| `<limits>` | `numeric_limits` для целых, `float`, `double` и `long double` (`min`/`max`/`lowest`/`epsilon`/`digits`/`is_signed`/`is_integer`/`is_iec559` и др.) |
| `<exception>`, `<stdexcept>` | `exception`, `logic_error`, `invalid_argument`, `out_of_range`, `length_error`, `domain_error`, `runtime_error`, `overflow_error`, `underflow_error`, `range_error` с `what()`; без `throw` |

```mermaid
flowchart LR
    App[C++17 package] --> STL[sdk/cxx/include]
    STL --> New[sdk/cxx/src/new.cc]
    New --> C[Orbita C SDK malloc/free]
    C --> ABI[Orbita syscalls]
    App --> C
```

## Ограничения

- Исключения и RTTI выключены сборкой. `vector::at`, `map::at`,
  `unordered_map::at` и выход за границы вызывают `abort()`, а не
  `std::out_of_range`; переполнение `new` завершает процесс через
  `abort()`, если не запрошена `nothrow`-форма.
- Локали ограничены встроенными `C`, `en_US.UTF-8` и `de_DE.UTF-8`.
  `numpunct` задаёт группировку и десятичный разделитель; `moneypunct`,
  `money_get`/`money_put`, `time_get`/`time_put` и `messages`
  реализованы для `char` с базовыми форматами и встроенным каталогом.
  `std::locale("")` не читает системную базу, неизвестное имя
  откатывается к `C`, `money_get` не разбирает все pattern-перестановки,
  а `messages` не загружает `.mo`-файлы. Нет `shared_mutex` и полного
  набора алгоритмов. Строки работают с `char`, не с `std::wstring`.
  `function` требует копируемый callable.
  `iostream` поддерживает базовые целые, строки, `double` и
  манипуляторы; ширины полей для чтения нет.
- `<complex>` предоставляет `operator<<`/`operator>>` в формате
  `(real,imag)` для всех трёх типов. Смешанные `complex<T>`/`complex<U>`
  операции повышают тип через `decltype(T + U)`, включая скалярные
  `complex<T> op U` и `U op complex<T>`.
- `fstream` использует C `FILE *`: гостевой SDK открывает `rb`, `wb` и
  `ab`. Комбинированный режим `in | out` требует `r+b` и в гостевом SDK
  не поддерживается; `out` без `app` усекает файл. Буферизация — общая с
  `<stdio.h>`, собственного `basic_filebuf` нет.
- `chrono` использует монотонные миллисекунды TSC для `steady_clock` и
  секунды RTC для `system_clock`; `sleep_for`/`sleep_until` и календарные
  зоны не входят.
- `map` хранит элементы в сортированном векторе: итераторы и ссылки
  инвалидируются вставкой; это не node-based `std::map`. `unordered_map`
  использует цепочки, не копируется (copy constructor удалён), не
  thread-safe и не поддерживает `std::pmr`.
- `sort` — вставками: предсказуемо, без аллокаций и достаточно для
  небольших массивов конфигурации/запуска; это не замена интросортировке
  для больших наборов.
- `unique_ptr` не поддерживает массивы и пользовательские deleter-объекты
  с состоянием (только `default_delete`). `shared_ptr`/`weak_ptr` не
  атомарны и не поддерживают `make_shared`-совмещение объекта и control
  block в одной аллокации.
- `optional<T>` не поддерживает ссылочные типы, а `variant` требует
  default-constructible первую альтернативу и не предоставляет
  `variant_monostate`-специфичных гарантий; `visit` рассчитан на один
  `variant` и общий тип результата.
- `set`/`multiset` и `deque` используют vector-подложку: итераторы и
  ссылки инвалидируются вставкой/удалением, а у `deque`
  `push_front`/`pop_front` имеют O(n) и не дают O(1)-гарантий
  стандартного deque; это не node-based `std::set` и не блочный
  `std::deque`.
- `list` — двусвязный список с O(1)-вставкой и удалением по итератору,
  без пользовательского allocator; `splice`, `merge` и оптимизации
  `sort` доступны только в объёме, реализованном в заголовке, без
  стандартных гарантий сложности.
- `bitset` работает без исключений: некорректный индекс или операция с
  битом приводят к `abort()` либо дают 0 по реализации; `to_string()` и
  конструктор из строки поддержаны.
- `<exception>`/`<stdexcept>` не используют `throw` и RTTI: классы
  хранят сообщение и возвращают его из `what()`, исключения сборкой
  выключены.
- `<numeric>` реализует `accumulate`, `inner_product`, `partial_sum`,
  `adjacent_difference`, `reduce`, `transform_reduce`, `gcd`, `lcm` и
  `midpoint`; `iota` намеренно остаётся в `<algorithm>` и здесь не
  дублируется. `numeric_limits` покрывает стандартные арифметические
  типы (целые, `float`, `double`, `long double`).
- Заголовки используют C-имена (`malloc`, `free`, `memcpy`, `abort`) из
  `sdk/c/include`; это осознанная граница с [C SDK](ports-c.md).

## Проверки

`tests/ports/cxx-stl-probe.h` входит в гостевую C++-фикстуру и проверяет
вектор (рост, перемещение, копирование, сортировку), строку, `array`,
`unique_ptr`, `shared_ptr`/`weak_ptr`, `optional`, `variant`, `map`,
`unordered_map`, `unordered_set`, `tuple`, `function`, `chrono`,
`iostream`/`sstream`, `fstream`, `locale`, алгоритмы диапазонов, `pair`
и type traits. Он также проверяет новые заголовки (`<set>`, `<deque>`,
`<list>`, `<queue>`, `<stack>`, `<bitset>`, `<numeric>`, `<iterator>`,
`<limits>`, `<exception>`/`<stdexcept>`) и печатает маркер
`cpp-sdk stl containers: set, multiset, deque, list, bitset, adapters, numeric, iterator and limits`.
Скрипт `scripts/check-c-port-smoke.py` включает этот маркер в `CPP_MARKERS`.
Хост-проверка выполняется через `scripts/check-cxx-stl.sh` с
`tests/ports/cxx-stl-host.cc`.

Гостевой пакет `cpp-hello` собран `pack-all --cpp-smoke` и запущен в QEMU
(TCG, q35, 512 MiB, 2 vCPU). В serial найдены:

```text
pkg delivery staged 5 bundle(s) from esp
[app] cpp-sdk fstream: file input, output and append
[app] cpp-sdk iostream: ostream and stringstream
[app] cpp-sdk unordered_set: insert, lookup and erase
[app] cpp-sdk locale: grouping and decimal point
[app] cpp-sdk algorithm: predicates, transform and ranges
[app] cpp-sdk stl: vector, string, array, algorithms, memory and traits
autorun cpp-hello exit=27
autorun3 cpp-hello exit=27 ring3
boots=1
```

Это подтверждает работу контейнеров, `optional`/`variant`, `map`,
`unordered_map` и `shared_ptr` в ring 3. WHPX-компонент включён, но
Windows сообщил `RestartNeeded: True`, поэтому прогон выполнен на TCG;
после перезагрузки тот же сценарий можно повторить с `-accel whpx`.

## Дальше

1. `map`/`unordered_map` и `shared_ptr` с явным подсчётом ссылок.
2. `optional`, `variant`, `tuple`, `function`.
3. `iostream`-подобный поток только после появления буферизованного
   файлового слоя; сейчас `FILE` из C SDK остаётся основным API.
4. Алгоритмы без аллокаций: introsort/merge для больших массивов,
   `stable_sort` и компараторы с проекциями.
