#ifndef ORBITA_CXX_STL_PROBE_H
#define ORBITA_CXX_STL_PROBE_H

#include <algorithm>
#include <array>
#include <bitset>
#include <cassert>
#include <cctype>
#include <cfloat>
#include <chrono>
#include <climits>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <math.h>
#include <string.h>
#include <complex>
#include <deque>
#include <exception>
#include <fstream>
#include <functional>
#include <initializer_list>
#include <iomanip>
#include <iostream>
#include <iterator>
#include <limits>
#include <list>
#include <locale>
#include <map>
#include <memory>
#include <numeric>
#include <optional>
#include <queue>
#include <random>
#include <set>
#include <sstream>
#include <stack>
#include <stdexcept>
#include <string>
#include <tuple>
#include <type_traits>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <variant>
#include <vector>

static_assert(std::is_integral<int>::value, "type_traits integral");
static_assert(!std::is_integral<float>::value, "type_traits floating");
static_assert(std::is_same<int, int>::value, "type_traits identity");
static_assert(std::is_same<std::remove_reference<int &>::type, int>::value,
              "type_traits reference");

static int cxx_stl_probe(bool file_streams = true) {
    std::vector<int> values{5, 2, 9, 1};
    if (values.size() != 4 || values[0] != 5 || values.back() != 1) return 1;
    values.push_back(3);
    values.emplace_back(7);
    if (values.size() != 6 || values[4] != 3 || values[5] != 7) return 2;
    values.pop_back();
    values.resize(8, -1);
    if (values.size() != 8 || values[7] != -1) return 3;
    values.shrink_to_fit();
    if (values.capacity() != values.size()) return 4;
    std::sort(values.begin(), values.end());
    if (values.front() != -1 || values.back() != 9) return 5;
    if (std::find(values.begin(), values.end(), 3) == values.end()) return 6;
    if (std::count(values.begin(), values.end(), -1) != 3) return 7;

    std::vector<int> copy(values);
    if (copy != values) return 8;
    std::vector<int> moved(std::move(copy));
    if (moved != values || copy.size() != 0) return 9;
    copy = moved;
    if (copy != values) return 10;

    std::string text("hello");
    text += " world";
    if (text.size() != 11 || text.find("world") != 6 || text[0] != 'h') return 11;
    if (text.substr(6, 5) != std::string("world")) return 12;
    if ((text + "!") != std::string("hello world!")) return 13;
    text.push_back('?');
    if (text.back() != '?' || text.c_str()[text.size()] != '\0') return 14;
    std::string other = std::move(text);
    if (other.compare("hello world?") != 0 || text.size() != 0) return 15;

    std::array<int, 4> numbers{{4, 3, 2, 1}};
    std::sort(numbers.begin(), numbers.end());
    if (numbers.front() != 1 || numbers.back() != 4) return 16;
    numbers.fill(6);
    if (numbers[2] != 6 || std::count(numbers.begin(), numbers.end(), 6) != 4) return 17;

    std::unique_ptr<int> owned = std::make_unique<int>(42);
    if (!owned || *owned != 42) return 18;
    std::unique_ptr<int> transferred(std::move(owned));
    if (owned || !transferred || *transferred != 42) return 19;

    std::pair<int, std::string> pair = std::make_pair(3, std::string("x"));
    if (pair.first != 3 || pair.second != "x") return 20;
    int left = 3, right = 7;
    std::swap(left, right);
    if (left != 7 || right != 3) return 21;

    std::array<int, 3> sorted{{10, 20, 30}};
    if (!std::binary_search(sorted.begin(), sorted.end(), 20)
        || std::binary_search(sorted.begin(), sorted.end(), 25)) return 22;

    std::optional<int> number;
    if (number || number.has_value() || number.value_or(9) != 9) return 23;
    number = 5;
    if (!number || *number != 5 || number.value_or(9) != 5) return 23;
    number.reset();
    if (number.has_value()) return 23;
    std::optional<std::string> optional_text(std::string("optional"));
    if (!optional_text || *optional_text != "optional" || optional_text->size() != 8) return 24;
    std::optional<std::string> optional_copy(optional_text);
    if (optional_copy != optional_text) return 24;

    std::variant<int, std::string> choice;
    if (choice.index() != 0 || std::get<int>(choice) != 0) return 25;
    choice = std::string("variant");
    if (choice.index() != 1 || !std::holds_alternative<std::string>(choice)
        || std::get<std::string>(choice) != "variant") return 26;
    if (std::get_if<int>(&choice) != nullptr || std::get_if<std::string>(&choice) == nullptr)
        return 26;
    int visited = 0;
    std::visit([&visited](const auto &value) {
        using value_type = typename std::remove_cv<typename std::remove_reference<decltype(value)>::type>::type;
        if constexpr (std::is_same<value_type, std::string>::value) {
            if (value == "variant") visited = 2;
        } else {
            if (value == 0) visited = 1;
        }
    }, choice);
    if (visited != 2) return 27;

    std::map<std::string, int> counts;
    counts["b"] = 2;
    counts["a"] = 1;
    counts["c"] = 3;
    if (counts.size() != 3 || counts.at("b") != 2 || !counts.contains("a")
        || counts.contains("missing")) return 28;
    if (counts.find("a") == counts.end() || counts.find("a")->second != 1) return 28;
    int ordered_total = 0;
    std::string ordered_keys;
    for (const auto &item : counts) {
        ordered_total += item.second;
        ordered_keys += item.first;
    }
    if (ordered_total != 6 || ordered_keys != "abc") return 29;
    if (counts.erase("b") != 1 || counts.size() != 2 || counts.contains("b")) return 29;
    std::pair<std::map<std::string, int>::iterator, bool> added =
        counts.insert(std::make_pair(std::string("d"), 4));
    if (!added.second || added.first->second != 4) return 29;

    std::unordered_map<std::string, int> table;
    table["one"] = 1;
    table["two"] = 2;
    table["three"] = 3;
    if (table.size() != 3 || table.at("two") != 2 || !table.contains("one")
        || table.contains("four")) return 30;
    if (table.find("three") == table.end() || table.find("three")->second != 3) return 30;
    int unordered_total = 0;
    for (const auto &item : table) unordered_total += item.second;
    if (unordered_total != 6) return 31;
    table.erase("two");
    if (table.size() != 2 || table.contains("two")) return 31;
    table.reserve(64);
    if (table.bucket_count() < 64 || table.size() != 2) return 31;

    std::unordered_set<std::string> tags;
    if (!tags.empty() || tags.size() != 0) return 41;
    std::pair<std::unordered_set<std::string>::iterator, bool> first_tag =
        tags.insert("alpha");
    if (!first_tag.second || *first_tag.first != "alpha") return 41;
    if (tags.insert("alpha").second) return 41;
    if (!tags.insert(std::string("beta")).second) return 41;
    if (!tags.emplace("gamma").second) return 41;
    if (tags.size() != 3 || !tags.contains("beta") || tags.count("alpha") != 1)
        return 41;
    if (tags.find("gamma") == tags.end() || *tags.find("gamma") != "gamma")
        return 41;
    std::string::size_type tag_length = 0;
    std::string::size_type tag_count = 0;
    for (const auto &tag : tags) {
        tag_length += tag.size();
        ++tag_count;
    }
    if (tag_count != 3 || tag_length != 14) return 41;
    tags.reserve(64);
    if (tags.bucket_count() < 64 || tags.size() != 3) return 41;
    if (tags.erase("beta") != 1 || tags.contains("beta")) return 41;
    if (tags.erase("beta") != 0) return 41;
    std::unordered_set<std::string> moved_tags(std::move(tags));
    if (moved_tags.size() != 2 || !moved_tags.contains("alpha")) return 41;
    moved_tags.clear();
    if (!moved_tags.empty()) return 41;

    std::unordered_set<int> number_set;
    for (int value = 0; value < 20; ++value) number_set.insert(value * 3);
    if (number_set.size() != 20 || !number_set.contains(57)
        || number_set.contains(58)) return 41;

    std::ostringstream classic_numbers;
    classic_numbers << 1234567 << ' ' << std::fixed << std::setprecision(2)
                    << 1234.5;
    if (classic_numbers.str() != "1234567 1234.50") return 42;
    std::locale german("de_DE.UTF-8");
    if (german.name() != "de_DE.UTF-8") return 42;
    if (!std::has_facet<std::numpunct<char>>(german)
        || std::use_facet<std::numpunct<char>>(german).decimal_point() != ','
        || std::use_facet<std::numpunct<char>>(german).thousands_sep() != '.')
        return 42;
    std::ostringstream localized;
    std::locale previous_locale = localized.imbue(german);
    if (previous_locale.name() != "C") return 42;
    localized << 1234567 << ' ' << std::fixed << std::setprecision(2)
              << 1234.5;
    if (localized.str() != "1.234.567 1.234,50") return 42;
    std::ostringstream english;
    english.imbue(std::locale("en_US.UTF-8"));
    english << 1234567 << ' ' << std::fixed << std::setprecision(2)
            << 1234.5;
    if (english.str() != "1,234,567 1,234.50") return 42;
    if (std::locale("unknown_LOCALE").name() != "C") return 42;

    std::vector<int> algo{5, 1, 4, 2, 3, 2};
    if (!std::all_of(algo.begin(), algo.end(), [](int item) { return item > 0; })
        || !std::any_of(algo.begin(), algo.end(), [](int item) { return item == 4; })
        || !std::none_of(algo.begin(), algo.end(), [](int item) { return item == 9; }))
        return 43;
    if (std::find_if_not(algo.begin(), algo.end(),
                         [](int item) { return item > 0; }) != algo.end())
        return 43;
    if (std::count_if(algo.begin(), algo.end(),
                      [](int item) { return item % 2 == 0; }) != 3)
        return 43;
    std::vector<int> doubled(algo.size());
    std::transform(algo.begin(), algo.end(), doubled.begin(),
                   [](int item) { return item * 2; });
    if (doubled[0] != 10 || doubled.back() != 4) return 43;
    int evens[8] = {0};
    int *evens_end = std::copy_if(algo.begin(), algo.end(), evens,
                                  [](int item) { return item % 2 == 0; });
    if (evens_end - evens != 3 || evens[0] != 4 || evens[1] != 2) return 43;
    int replaced[6] = {0};
    int *replaced_end = std::replace_copy(algo.begin(), algo.end(), replaced, 2, 9);
    if (replaced_end - replaced != 6 || replaced[3] != 9 || replaced[5] != 9)
        return 43;
    int kept[6] = {0};
    int *kept_end = std::remove_copy(algo.begin(), algo.end(), kept, 2);
    if (kept_end - kept != 4) return 43;
    std::vector<int> repeated{1, 1, 2, 2, 2, 3};
    int unique_values[8] = {0};
    int *unique_end = std::unique_copy(repeated.begin(), repeated.end(), unique_values);
    if (unique_end - unique_values != 3 || unique_values[2] != 3) return 43;
    std::vector<int> rotated{1, 2, 3, 4, 5};
    std::rotate(rotated.begin(), rotated.begin() + 2, rotated.end());
    if (rotated[0] != 3 || rotated[2] != 5 || rotated[4] != 2) return 43;
    std::vector<int> sorted_values{1, 2, 2, 4, 4, 5};
    if (*std::upper_bound(sorted_values.begin(), sorted_values.end(), 2) != 4)
        return 43;
    if (!std::is_sorted(sorted_values.begin(), sorted_values.end())
        || std::is_sorted(algo.begin(), algo.end())) return 43;
    if (std::clamp(12, 0, 10) != 10 || std::clamp(-2, 0, 10) != 0) return 43;
    int lhs[4] = {1, 2, 3, 4};
    int rhs[4] = {1, 2, 9, 4};
    std::pair<int *, int *> difference = std::mismatch(lhs, lhs + 4, rhs);
    if (difference.first - lhs != 2) return 43;
    int sums[4] = {0};
    std::transform(lhs, lhs + 4, rhs, sums,
                   [](int left, int right) { return left + right; });
    if (sums[2] != 12) return 43;
    int sequence[4] = {0};
    int next = 1;
    std::generate(sequence, sequence + 4, [&next]() { return next++; });
    if (sequence[3] != 4) return 43;

    std::shared_ptr<std::string> owner = std::make_shared<std::string>("shared");
    std::weak_ptr<std::string> observer(owner);
    if (owner.use_count() != 1 || observer.expired() || !owner) return 32;
    std::shared_ptr<std::string> second = observer.lock();
    if (!second || second.use_count() != 2 || *second != "shared") return 32;
    owner.reset();
    second.reset();
    if (!observer.expired() || observer.lock()) return 33;

    std::tuple<int, std::string> tuple = std::make_tuple(7, std::string("tuple"));
    if (std::get<0>(tuple) != 7 || std::get<1>(tuple) != "tuple") return 34;
    if (std::tuple_size<decltype(tuple)>::value != 2) return 34;
    if (!std::is_same<std::tuple_element<1, decltype(tuple)>::type, std::string>::value)
        return 34;
    int tied_number = 1;
    std::string tied_text = "a";
    auto tied = std::tie(tied_number, tied_text);
    if (&std::get<0>(tied) != &tied_number || &std::get<1>(tied) != &tied_text)
        return 34;

    std::function<int(int)> transform = [](int value) { return value * 3; };
    if (!transform || transform(4) != 12) return 35;
    std::function<int(int)> function_copied(transform);
    if (function_copied(2) != 6) return 35;
    std::function<int(int)> function_moved(std::move(function_copied));
    if (function_copied || !function_moved || function_moved(3) != 9) return 35;
    transform = nullptr;
    if (transform) return 35;
    transform = function_moved;
    if (!transform || transform(5) != 15) return 35;

    using namespace std::chrono;
    const auto short_duration = milliseconds(1500);
    if (duration_cast<seconds>(short_duration).count() != 1) return 36;
    if (duration_cast<milliseconds>(seconds(2)).count() != 2000) return 36;
    if ((short_duration + milliseconds(500)).count() != 2000) return 36;
    if (milliseconds(1000) != seconds(1)) return 36;
    const auto steady_start = steady_clock::now();
    const auto steady_end = steady_start + milliseconds(250);
    if (steady_end.time_since_epoch().count()
        != steady_start.time_since_epoch().count() + 250) return 36;
    if (system_clock::now().time_since_epoch().count() <= 0) return 36;

    std::ostringstream output;
    output << "n=" << 42 << ' ' << std::hex << 255 << std::dec << " tail";
    if (output.str() != "n=42 ff tail") return 37;
    std::ostringstream padded;
    padded << std::setw(5) << std::setfill('0') << 42;
    if (padded.str() != "00042") return 37;
    std::ostringstream real;
    real << std::fixed << std::setprecision(2) << 1.5;
    if (real.str() != "1.50") return 37;
    std::istringstream input("12 word");
    int parsed_number = 0;
    std::string word;
    input >> parsed_number >> word;
    if (parsed_number != 12 || word != "word") return 38;
    std::stringstream combined;
    combined << "abc 7";
    std::string text_value;
    int int_value = 0;
    combined >> text_value >> int_value;
    if (text_value != "abc" || int_value != 7) return 38;
    std::istringstream lines("first\nsecond");
    std::string line;
    std::getline(lines, line);
    if (line != "first") return 38;

    std::cout << "cpp-sdk iostream: ostream and stringstream\n";
    if (!file_streams) return 0;
    const char stream_path[] = "fstream-probe.tmp";
    {
        std::ofstream out(stream_path);
        if (!out.is_open()) return 39;
        out << "hello " << 42;
        out.close();
        if (out.is_open()) return 39;
    }
    {
        std::ifstream in(stream_path);
        std::string file_word;
        int file_number = 0;
        in >> file_word >> file_number;
        if (!in.is_open() || file_word != "hello" || file_number != 42) return 39;
        in.close();
    }
    {
        std::ofstream app(stream_path, std::ios::out | std::ios::app);
        if (!app.is_open()) return 39;
        app << '!';
        app.flush();
        app.close();
    }
    {
        std::ifstream in(stream_path);
        std::string whole;
        std::getline(in, whole);
        if (whole != "hello 42!") return 39;
        if (!in.seekg(6, std::ios::beg)) return 39;
        const int marker = in.get();
        if (marker != '4') return 39;
    }
    std::ifstream missing("fstream-probe-absent.tmp");
    if (missing.is_open()) return 40;
    ::remove(stream_path);

    std::cout << "cpp-sdk fstream: file input, output and append\n";
    std::cout << "cpp-sdk unordered_set: insert, lookup and erase\n";
    std::cout << "cpp-sdk locale: grouping and decimal point\n";
    std::cout << "cpp-sdk algorithm: predicates, transform and ranges\n";

    const std::complex<double> z(3.0, 4.0);
    if (std::abs(z) != 5.0) return 41;
    if (std::real(z) != 3.0 || std::imag(z) != 4.0) return 41;
    if (std::norm(z) != 25.0) return 41;
    if (std::conj(z) != std::complex<double>(3.0, -4.0)) return 41;
    if (std::abs(std::exp(std::complex<double>(0.0, 0.0))
                 - std::complex<double>(1.0, 0.0)) > 1e-15) return 41;
    const std::complex<double> complex_sine =
        std::sin(std::complex<double>(0.5, 0.25));
    const std::complex<double> expected_sine(
        sin(0.5) * cosh(0.25), cos(0.5) * sinh(0.25));
    if (std::abs(complex_sine - expected_sine) > 1e-15) return 41;
    const std::complex<double> complex_arc =
        std::asin(std::complex<double>(0.5, 0.0));
    if (std::abs(complex_arc - std::complex<double>(0.5235987755982989, 0.0))
        > 1e-15) return 41;
    if (std::abs(std::sqrt(std::complex<double>(-1.0, 0.0))
                 - std::complex<double>(0.0, 1.0)) > 1e-15) return 41;
    if (std::abs(std::pow(std::complex<double>(2.0, 0.0),
                          std::complex<double>(10.0, 0.0))
                 - std::complex<double>(1024.0, 0.0)) > 1e-9) return 41;
    const std::complex<double> projected =
        std::proj(std::complex<double>((double)INFINITY, -2.0));
    if (!isinf(projected.real()) || projected.imag() != 0.0) return 41;

    const std::complex<float> float_z(3.0f, 4.0f);
    if (std::abs(float_z) != 5.0f) return 42;
    if (std::abs(std::exp(float_z * 0.0f)
                 - std::complex<float>(1.0f, 0.0f)) > 1e-6f) return 42;
    const std::complex<long double> long_z(3.0L, 4.0L);
    if (std::abs(long_z) != 5.0L) return 42;
    const std::complex<long double> long_sine =
        std::sin(std::complex<long double>(0.5L, 0.25L));
    const std::complex<long double> expected_long_sine(
        sinl(0.5L) * coshl(0.25L), cosl(0.5L) * sinhl(0.25L));
    if (std::abs(long_sine - expected_long_sine) > 1e-17L) return 42;

    std::cout << "cpp-sdk complex: arithmetic, transcendentals and proj\n";

    std::ostringstream complex_out;
    complex_out << std::complex<double>(1.5, -2.25);
    if (complex_out.str() != std::string("(1.5,-2.25)")) return 43;
    std::istringstream complex_in(std::string("(3.5,-4.5)"));
    std::complex<double> parsed_complex;
    complex_in >> parsed_complex;
    if (parsed_complex != std::complex<double>(3.5, -4.5)) return 43;
    std::istringstream spaced_in(std::string(" ( 1.25 , 2.5 ) "));
    std::complex<float> parsed_float;
    spaced_in >> parsed_float;
    if (parsed_float != std::complex<float>(1.25f, 2.5f)) return 43;
    std::ostringstream long_out;
    long_out << std::complex<long double>(1.5L, -2.5L);
    if (long_out.str() != std::string("(1.5,-2.5)")) return 43;
    std::istringstream long_in(std::string("(1.5,-2.5)"));
    std::complex<long double> parsed_long;
    long_in >> parsed_long;
    if (parsed_long != std::complex<long double>(1.5L, -2.5L)) return 43;
    std::cout << "cpp-sdk complex stream: output and input round-trip\n";

    const std::complex<double> mixed_wide(1.5, 2.5);
    const std::complex<float> mixed_narrow(0.5f, -1.0f);
    const auto mixed_sum = mixed_wide + mixed_narrow;
    static_assert(std::is_same<decltype(mixed_sum),
                               const std::complex<double>>::value,
                  "mixed sum promotes to double");
    if (mixed_sum != std::complex<double>(2.0, 1.5)) return 44;
    const auto mixed_product = mixed_narrow * mixed_wide;
    if (mixed_product != std::complex<double>(3.25, -0.25)) return 44;
    const auto mixed_quotient_value = mixed_wide / mixed_narrow;
    if (std::abs(mixed_quotient_value
                 - std::complex<double>(-1.4, 2.2)) > 1e-15) return 44;
    if (!(mixed_narrow == std::complex<double>(0.5, -1.0))) return 44;
    std::complex<float> mixed_assigned;
    mixed_assigned = mixed_wide;
    if (mixed_assigned != std::complex<float>(1.5f, 2.5f)) return 44;
    const auto mixed_scalar_left = 2 * mixed_narrow;
    static_assert(std::is_same<decltype(mixed_scalar_left),
                               const std::complex<float>>::value,
                  "int scalar promotes to float complex");
    const auto mixed_scalar_right = 2.5f + mixed_wide;
    if (mixed_scalar_right != std::complex<double>(4.0, 2.5)) return 44;
    const auto mixed_long = std::complex<long double>(1.0L, 2.0L)
        + std::complex<double>(0.5, 0.25);
    static_assert(std::is_same<decltype(mixed_long),
                               const std::complex<long double>>::value,
                  "long double promotes to long double");
    if (mixed_long != std::complex<long double>(1.5L, 2.25L)) return 44;
    std::cout << "cpp-sdk complex mixed: promoted arithmetic and assignment\n";

    const std::locale english_locale("en_US.UTF-8");
    const std::locale german_locale("de_DE.UTF-8");
    if (!std::has_facet<std::moneypunct<char>>(english_locale)
        || !std::has_facet<std::money_get<char>>(german_locale)
        || !std::has_facet<std::time_get<char>>(english_locale)
        || !std::has_facet<std::messages<char>>(german_locale)) return 45;
    const std::moneypunct<char> &english_money =
        std::use_facet<std::moneypunct<char>>(english_locale);
    if (english_money.curr_symbol() != std::string("$")
        || english_money.decimal_point() != '.' || english_money.frac_digits() != 2)
        return 45;
    const std::moneypunct<char> &german_money =
        std::use_facet<std::moneypunct<char>>(german_locale);
    if (german_money.curr_symbol() != std::string("EUR")
        || german_money.decimal_point() != ',' || german_money.thousands_sep() != '.')
        return 45;
    const std::money_put<char> &money_putter =
        std::use_facet<std::money_put<char>>(english_locale);
    if (money_putter.put(false, english_locale, 1234.5L) != std::string("$1,234.50"))
        return 45;
    if (money_putter.put(false, english_locale, -5.0L) != std::string("-$5.00"))
        return 45;
    if (money_putter.put(false, german_locale, 1234.5L) != std::string("1.234,50 EUR"))
        return 45;
    const std::money_get<char> &money_getter =
        std::use_facet<std::money_get<char>>(english_locale);
    bool money_ok = false;
    const long double amount = money_getter.get(std::string("$1,234.50"),
                                                english_locale, false, &money_ok);
    if (!money_ok || fabs((double)(amount - 1234.5L)) > 1e-9) return 45;
    const long double german_amount = money_getter.get(std::string("1.234,50 EUR"),
                                                       german_locale, false);
    if (fabs((double)(german_amount - 1234.5L)) > 1e-9) return 45;
    char money_buffer[64];
    char *money_end = money_putter.put(money_buffer, false, english_locale, ' ', 7.25L);
    *money_end = '\0';
    if (std::string(money_buffer) != std::string("$7.25")) return 45;

    struct tm parsed_time;
    memset(&parsed_time, 0, sizeof parsed_time);
    const std::time_get<char> &time_reader =
        std::use_facet<std::time_get<char>>(english_locale);
    if (!time_reader.get_time(std::string("12:34:56"), english_locale, &parsed_time)
        || parsed_time.tm_hour != 12 || parsed_time.tm_min != 34
        || parsed_time.tm_sec != 56) return 46;
    if (!time_reader.get_date(std::string("12/31/2026"), english_locale, &parsed_time)
        || parsed_time.tm_year != 126 || parsed_time.tm_mon != 11
        || parsed_time.tm_mday != 31) return 46;
    if (!time_reader.get_date(std::string("31.12.2026"), german_locale, &parsed_time)
        || parsed_time.tm_mon != 11 || parsed_time.tm_mday != 31) return 46;
    if (!time_reader.get_weekday(std::string("Friday"), english_locale, &parsed_time)
        || parsed_time.tm_wday != 5) return 46;
    if (!time_reader.get_monthname(std::string("December"), english_locale, &parsed_time)
        || parsed_time.tm_mon != 11) return 46;
    const std::time_put<char> &time_writer =
        std::use_facet<std::time_put<char>>(english_locale);
    if (time_writer.put(parsed_time, english_locale, "%Y-%m-%d %H:%M:%S")
        != std::string("2026-12-31 12:34:56")) return 46;

    const std::messages<char> &catalog_facet =
        std::use_facet<std::messages<char>>(english_locale);
    const std::messages<char>::catalog catalog =
        catalog_facet.open(std::string("messages.mo"), english_locale);
    if (catalog < 0
        || catalog_facet.get(catalog, 1, std::string("fallback"))
           != std::string("file not found")) return 47;
    const std::messages<char> &german_catalog =
        std::use_facet<std::messages<char>>(german_locale);
    if (german_catalog.get(german_catalog.open(std::string("messages.mo"),
                                               german_locale),
                           1, std::string("fallback"))
        != std::string("Datei nicht gefunden")) return 47;
    catalog_facet.close(catalog);
    std::cout << "cpp-sdk locale facets: money, time and messages\n";

    std::vector<int> algorithm_data{5, 1, 4, 2, 3, 2};
    auto even_end = std::partition(algorithm_data.begin(), algorithm_data.end(),
                                   [](int value) { return value % 2 == 0; });
    if (!std::is_partitioned(algorithm_data.begin(), algorithm_data.end(),
                             [](int value) { return value % 2 == 0; })) return 48;
    if (even_end != std::partition_point(algorithm_data.begin(),
                                         algorithm_data.end(),
                                         [](int value) { return value % 2 == 0; }))
        return 48;
    std::vector<int> stable_values{5, 1, 4, 2, 3, 2};
    std::stable_partition(stable_values.begin(), stable_values.end(),
                          [](int value) { return value % 2 == 0; });
    if (stable_values[0] != 4 || stable_values[1] != 2
        || stable_values[2] != 2) return 48;
    if (std::adjacent_find(stable_values.begin(), stable_values.end())
        == stable_values.end()) return 48;
    const std::vector<int> search_pattern{4, 2};
    if (std::search(stable_values.begin(), stable_values.end(),
                    search_pattern.begin(), search_pattern.end())
        == stable_values.end()) return 48;
    const std::vector<int> repeats{1, 1, 1, 2, 1, 1};
    const std::vector<int> pair_pattern{1, 1};
    const auto three = std::search_n(repeats.begin(), repeats.end(), 3, 1);
    if (three == repeats.end()) return 48;
    const auto last_pair = std::find_end(repeats.begin(), repeats.end(),
                                         pair_pattern.begin(), pair_pattern.end());
    if (last_pair == repeats.end() || last_pair - repeats.begin() != 4)
        return 48;
    const std::vector<int> lex_left{1, 2, 3}, lex_right{1, 2, 4};
    if (!std::lexicographical_compare(lex_left.begin(), lex_left.end(),
                                      lex_right.begin(), lex_right.end()))
        return 48;
    if (!std::equal(lex_left.begin(), lex_left.end(), lex_left.begin(),
                    [](int a, int b) { return a == b; })) return 48;

    const std::vector<int> merge_left{1, 3, 5}, merge_right{2, 4, 6};
    std::vector<int> merged(6);
    std::merge(merge_left.begin(), merge_left.end(), merge_right.begin(),
               merge_right.end(), merged.begin());
    if (merged[0] != 1 || merged[5] != 6) return 48;
    if (!std::includes(merged.begin(), merged.end(), merge_left.begin(),
                       merge_left.end())) return 48;
    std::vector<int> set_output(12);
    auto set_end = std::set_union(merge_left.begin(), merge_left.end(),
                                  merge_right.begin(), merge_right.end(),
                                  set_output.begin());
    if (set_end - set_output.begin() != 6) return 48;
    set_end = std::set_intersection(merge_left.begin(), merge_left.end(),
                                    merge_right.begin(), merge_right.end(),
                                    set_output.begin());
    if (set_end != set_output.begin()) return 48;
    set_end = std::set_difference(merge_left.begin(), merge_left.end(),
                                  merge_right.begin(), merge_right.end(),
                                  set_output.begin());
    if (set_end - set_output.begin() != 3) return 48;
    set_end = std::set_symmetric_difference(
        merge_left.begin(), merge_left.end(), merge_right.begin(),
        merge_right.end(), set_output.begin());
    if (set_end - set_output.begin() != 6) return 48;

    std::vector<int> algo_sorted{3, 1, 2};
    std::stable_sort(algo_sorted.begin(), algo_sorted.end());
    if (algo_sorted[0] != 1 || algo_sorted[2] != 3) return 48;
    std::stable_sort(algo_sorted.begin(), algo_sorted.end(),
                     [](int a, int b) { return a > b; });
    if (algo_sorted[0] != 3 || algo_sorted[2] != 1) return 48;
    if (std::min_element(algo_sorted.begin(), algo_sorted.end(),
                         [](int a, int b) { return a < b; })
        != algo_sorted.begin() + 2) return 48;
    if (std::max_element(algo_sorted.begin(), algo_sorted.end(),
                         [](int a, int b) { return a < b; })
        != algo_sorted.begin()) return 48;
    if (std::lower_bound(algo_sorted.begin(), algo_sorted.end(), 2,
                         [](int a, int b) { return a > b; })
        != algo_sorted.begin() + 1) return 48;
    if (!std::binary_search(algo_sorted.begin(), algo_sorted.end(), 1,
                            [](int a, int b) { return a > b; })) return 48;
    if (!std::is_sorted(algo_sorted.begin(), algo_sorted.end(),
                        [](int a, int b) { return a > b; })) return 48;

    std::vector<int> iota_values(5);
    std::iota(iota_values.begin(), iota_values.end(), 7);
    if (iota_values[0] != 7 || iota_values[4] != 11) return 48;

    std::vector<int> heap_values{3, 1, 4, 1, 5, 9, 2, 6};
    std::make_heap(heap_values.begin(), heap_values.end());
    if (!std::is_heap(heap_values.begin(), heap_values.end())
        || heap_values.front() != 9) return 49;
    heap_values.push_back(7);
    std::push_heap(heap_values.begin(), heap_values.end());
    if (!std::is_heap(heap_values.begin(), heap_values.end())
        || heap_values.front() != 9) return 49;
    std::pop_heap(heap_values.begin(), heap_values.end());
    if (heap_values.back() != 9) return 49;
    heap_values.pop_back();
    if (!std::is_heap(heap_values.begin(), heap_values.end())) return 49;
    std::sort_heap(heap_values.begin(), heap_values.end());
    for (std::size_t i = 1; i < heap_values.size(); ++i)
        if (heap_values[i - 1] > heap_values[i]) return 49;

    std::vector<int> min_heap{5, 1, 4, 2, 3};
    std::make_heap(min_heap.begin(), min_heap.end(),
                   [](int left, int right) { return left > right; });
    if (!std::is_heap(min_heap.begin(), min_heap.end(),
                      [](int left, int right) { return left > right; })
        || min_heap.front() != 1) return 49;
    std::cout << "cpp-sdk algorithm extended: partition, search, merge and sets\n";
    std::cout << "cpp-sdk heap algorithm: make, push, pop and sort\n";

    struct Lcg {
        unsigned state;
        unsigned operator()() {
            state = state * 1664525u + 1013904223u;
            return state;
        }
    };
    std::vector<int> shuffled{1, 2, 3, 4, 5, 6, 7, 8};
    std::vector<int> shuffled_again(shuffled);
    Lcg first_generator{12345};
    Lcg second_generator{12345};
    std::shuffle(shuffled.begin(), shuffled.end(), first_generator);
    std::shuffle(shuffled_again.begin(), shuffled_again.end(), second_generator);
    if (shuffled != shuffled_again) return 50;
    std::vector<int> sorted_shuffle(shuffled);
    std::sort(sorted_shuffle.begin(), sorted_shuffle.end());
    for (int i = 0; i < 8; ++i)
        if (sorted_shuffle[(std::size_t)i] != i + 1) return 50;

    std::vector<int> pool{1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
    std::vector<int> picked(4, 0);
    Lcg sample_generator{777};
    auto sample_end = std::sample(pool.begin(), pool.end(), picked.begin(), 4,
                                  sample_generator);
    if (sample_end != picked.begin() + 4) return 50;
    std::vector<int> sorted_picked(picked);
    std::sort(sorted_picked.begin(), sorted_picked.end());
    for (int i = 0; i < 4; ++i)
        if (sorted_picked[(std::size_t)i] < 1
            || sorted_picked[(std::size_t)i] > 10
            || (i > 0 && sorted_picked[(std::size_t)i]
                == sorted_picked[(std::size_t)(i - 1)])) return 50;
    std::vector<int> all_picked(pool.size(), 0);
    auto all_end = std::sample(pool.begin(), pool.end(), all_picked.begin(),
                               (decltype(pool.size()))pool.size(), sample_generator);
    if (all_end != all_picked.begin() + (decltype(pool.size()))pool.size())
        return 50;
    std::cout << "cpp-sdk random algorithms: shuffle and sample\n";

    std::minstd_rand0 engine0(1);
    if (engine0() != 16807u || engine0() != 282475249u) return 51;
    std::minstd_rand engine1(1);
    if (engine1() != 48271u || engine1() != 182605794u) return 51;
    std::minstd_rand0 engine_copy(1);
    engine_copy.discard(2);
    std::minstd_rand0 engine_compare(1);
    (void)engine_compare();
    (void)engine_compare();
    if (engine_copy != engine_compare) return 51;

    std::uniform_int_distribution<int> dice(1, 6);
    std::minstd_rand0 dice_engine(1234);
    for (int i = 0; i < 200; ++i) {
        const int value = dice(dice_engine);
        if (value < 1 || value > 6) return 51;
    }
    std::minstd_rand0 first_dice(99), second_dice(99);
    for (int i = 0; i < 20; ++i)
        if (dice(first_dice) != dice(second_dice)) return 51;

    std::uniform_real_distribution<double> unit(0.0, 1.0);
    std::minstd_rand0 real_engine(7);
    for (int i = 0; i < 100; ++i) {
        const double value = unit(real_engine);
        if (value < 0.0 || value >= 1.0) return 51;
    }
    std::cout << "cpp-sdk random engines: lcg and distributions\n";

    std::mt19937 twister(5489u);
    if (twister() != 3499211612u || twister() != 581869302u
        || twister() != 3890346734u) return 52;
    std::mt19937_64 twister64(5489u);
    const uint64_t first64 = twister64();
    if (first64 == 0) return 52;
    std::seed_seq seed_sequence_values{1, 2, 3, 4};
    std::mt19937 seeded_first(seed_sequence_values);
    std::mt19937 seeded_second(seed_sequence_values);
    for (int i = 0; i < 8; ++i)
        if (seeded_first() != seeded_second()) return 52;

    std::normal_distribution<double> normal(0.0, 1.0);
    std::minstd_rand0 normal_engine(42);
    double total = 0.0;
    for (int i = 0; i < 1000; ++i) total += normal(normal_engine);
    if (total < -500.0 || total > 500.0) return 52;
    std::bernoulli_distribution always_true(1.0);
    std::bernoulli_distribution always_false(0.0);
    for (int i = 0; i < 20; ++i)
        if (!always_true(normal_engine) || always_false(normal_engine))
            return 52;
    std::cout << "cpp-sdk random extended: mt19937, seed_seq and distributions\n";

    std::random_device device;
    if (device.min() != 0 || device.max() != 0xffffffffu) return 53;
    const double device_entropy = device.entropy();
    if (device_entropy != 0.0 && device_entropy != 32.0) return 53;
    if (device_entropy > 0.0) {
        unsigned previous = device();
        int changes = 0;
        for (int i = 0; i < 16; ++i) {
            const unsigned value = device();
            if (value != previous) ++changes;
            previous = value;
        }
        if (changes < 8) return 53;
        std::cout << "cpp-sdk random_device: secure source available\n";
    } else {
        unsigned char probe;
        if (getentropy(&probe, sizeof probe) != -1) return 53;
        std::cout << "cpp-sdk random_device: secure source unavailable\n";
    }

    std::minstd_rand0 distribution_engine(2024);
    std::exponential_distribution<double> exponential(2.0);
    double exponential_total = 0.0;
    for (int i = 0; i < 4000; ++i) exponential_total += exponential(distribution_engine);
    if (exponential_total / 4000.0 < 0.4
        || exponential_total / 4000.0 > 0.6) return 53;

    std::poisson_distribution<int> poisson(3.0);
    double poisson_total = 0.0;
    for (int i = 0; i < 2000; ++i) {
        const int value = poisson(distribution_engine);
        if (value < 0) return 53;
        poisson_total += value;
    }
    if (poisson_total / 2000.0 < 2.5 || poisson_total / 2000.0 > 3.5)
        return 53;

    std::gamma_distribution<double> gamma(2.0, 1.0);
    double gamma_total = 0.0;
    for (int i = 0; i < 3000; ++i) gamma_total += gamma(distribution_engine);
    if (gamma_total / 3000.0 < 1.7 || gamma_total / 3000.0 > 2.3)
        return 53;
    std::cout << "cpp-sdk random distributions: exponential, poisson and gamma\n";

    std::lognormal_distribution<double> lognormal(0.0, 1.0);
    double lognormal_total = 0.0;
    for (int i = 0; i < 3000; ++i) lognormal_total += lognormal(distribution_engine);
    if (lognormal_total / 3000.0 < 1.2 || lognormal_total / 3000.0 > 2.2)
        return 54;
    std::weibull_distribution<double> weibull(2.0, 1.0);
    double weibull_total = 0.0;
    for (int i = 0; i < 3000; ++i) weibull_total += weibull(distribution_engine);
    if (weibull_total / 3000.0 < 0.7 || weibull_total / 3000.0 > 1.1)
        return 54;
    std::extreme_value_distribution<double> extreme(0.0, 1.0);
    double extreme_total = 0.0;
    for (int i = 0; i < 3000; ++i) extreme_total += extreme(distribution_engine);
    if (extreme_total / 3000.0 < 0.3 || extreme_total / 3000.0 > 0.85)
        return 54;
    std::cauchy_distribution<double> cauchy(0.0, 1.0);
    const double cauchy_sample = cauchy(distribution_engine);
    if (cauchy_sample != cauchy_sample) return 54;
    std::chi_squared_distribution<double> chi(2.0);
    double chi_total = 0.0;
    for (int i = 0; i < 3000; ++i) chi_total += chi(distribution_engine);
    if (chi_total / 3000.0 < 1.6 || chi_total / 3000.0 > 2.4) return 54;
    std::student_t_distribution<double> student(5.0);
    double student_total = 0.0;
    for (int i = 0; i < 3000; ++i) student_total += student(distribution_engine);
    if (student_total / 3000.0 < -0.3 || student_total / 3000.0 > 0.3)
        return 54;
    std::fisher_f_distribution<double> fisher(5.0, 5.0);
    double fisher_total = 0.0;
    for (int i = 0; i < 3000; ++i) fisher_total += fisher(distribution_engine);
    if (fisher_total / 3000.0 < 1.2 || fisher_total / 3000.0 > 2.2)
        return 54;
    std::discrete_distribution discrete{1.0, 0.0, 3.0};
    int discrete_seen[3] = {0, 0, 0};
    for (int i = 0; i < 1000; ++i) {
        const int value = discrete(distribution_engine);
        if (value < 0 || value > 2) return 54;
        ++discrete_seen[value];
    }
    if (discrete_seen[1] != 0 || discrete_seen[2] <= discrete_seen[0])
        return 54;
    std::cout << "cpp-sdk random distributions: lognormal, weibull, chi2 and more\n";

    std::piecewise_constant_distribution<double> piecewise_constant(
        {0.0, 1.0, 3.0}, {1.0, 3.0});
    int second_interval = 0;
    for (int i = 0; i < 4000; ++i) {
        const double value = piecewise_constant(distribution_engine);
        if (value < 0.0 || value > 3.0) return 55;
        if (value >= 1.0) ++second_interval;
    }
    if (second_interval < 3300 || second_interval > 3550) return 55;

    std::piecewise_linear_distribution<double> piecewise_linear(
        {0.0, 1.0, 2.0}, {0.0, 2.0, 0.0});
    double linear_total = 0.0;
    for (int i = 0; i < 3000; ++i) {
        const double value = piecewise_linear(distribution_engine);
        if (value < 0.0 || value > 2.0) return 55;
        linear_total += value;
    }
    if (linear_total / 3000.0 < 0.9 || linear_total / 3000.0 > 1.1)
        return 55;
    std::cout << "cpp-sdk random piecewise: constant and linear\n";

    if (std::strlen("orbita") != 6 || !std::isalpha('A')) return 56;
    char *header_copy = static_cast<char *>(std::malloc(6));
    if (header_copy == nullptr) return 56;
    std::strcpy(header_copy, "cxx");
    const bool header_copy_ok = std::strlen(header_copy) == 3;
    std::free(header_copy);
    if (!header_copy_ok) return 56;
    char header_text[16];
    if (std::snprintf(header_text, sizeof header_text, "%d", 42) != 2
        || std::strcmp(header_text, "42") != 0) return 56;
    if (CHAR_BIT != 8 || FLT_RADIX != 2) return 56;
#ifndef NDEBUG
    volatile int assert_guard = 1;
    assert(assert_guard == 1);
#endif
    std::cout << "cpp-sdk C headers: cstring, cctype, cstdio, cstdlib, climits\n";

    if (std::sqrt(9.0f) != 3.0f || std::sqrt(9.0L) != 3.0L) return 57;
    if (std::pow(2.0f, 3.0f) != 8.0f) return 57;
    if (std::exp(0.0L) != 1.0L || std::log(1.0f) != 0.0f) return 57;
    if (std::sin(0.0L) != 0.0L || std::cos(0.0) != 1.0) return 57;
    if (std::floor(-1.5L) != -2.0L || std::trunc(-1.5) != -1.0) return 57;
    if (std::abs(-2.5f) != 2.5f || std::abs(-9) != 9) return 57;
#if defined(__clang__)
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wabsolute-value"
#endif
    if (std::abs(0u) != 0u || std::abs(123u) != 123u
        || std::abs(0xFFFFFFFFu) != 0xFFFFFFFFu) return 57;
    if (std::abs(123UL) != 123UL || std::abs(~0UL) != ~0UL) return 57;
    if (std::abs(123ULL) != 123ULL
        || std::abs(0xFFFFFFFFFFFFFFFFULL) != 0xFFFFFFFFFFFFFFFFULL) return 57;
#if defined(__clang__)
#pragma clang diagnostic pop
#endif
    if (std::fmin(1.0L, 2.0L) != 1.0L || std::fmax(1.0f, 2.0f) != 2.0f) return 57;
    if (std::hypot(3.0L, 4.0L) != 5.0L || std::cbrt(-8.0L) != -2.0L) return 57;
    if (std::acosh(2.0L) < 1.3169578969248166L || std::acosh(2.0L) > 1.3169578969248169L
        || std::asinh(1.0L) < 0.8813735870195429L || std::asinh(1.0L) > 0.8813735870195431L
        || std::atanh(0.5L) < 0.5493061443340548L || std::atanh(0.5L) > 0.5493061443340549L
        || std::expm1(1.0L) < 1.718281828459045L || std::expm1(1.0L) > 1.718281828459046L
        || std::log1p(1.0L) < 0.6931471805599452L || std::log1p(1.0L) > 0.6931471805599454L)
        return 57;
#if LDBL_MANT_DIG > DBL_MANT_DIG
    if (!(std::acosh(1.0L + 1e-18L) > 1.0e-9L)) return 57;
    if (!(std::asinh(1e-18L) > 0.99e-18L && std::asinh(1e-18L) < 1.01e-18L)) return 57;
    if (!(std::atanh(1e-18L) > 0.99e-18L && std::atanh(1e-18L) < 1.01e-18L)) return 57;
    if (!(std::expm1(1e-18L) > 0.99e-18L && std::expm1(1e-18L) < 1.01e-18L)) return 57;
    if (!(std::log1p(1e-18L) > 0.99e-18L && std::log1p(1e-18L) < 1.01e-18L)) return 57;
#endif
    if (!std::isnan(std::acosh(0.5L)) || !std::isnan(std::atanh(2.0L))) return 57;
    if (std::lround(2.6) != 3L || std::llrint(2.4L) != 2LL) return 57;
    if (!std::isfinite(1.0) || !std::isinf(INFINITY)) return 57;
    if (!std::isnan(std::nan("")) || std::signbit(0.0)) return 57;
    if (!std::isgreater(2.0f, 1.0f) || std::isunordered(1.0, 2.0)) return 57;
    int cmath_exponent = 0;
    if (std::frexp(8.0L, &cmath_exponent) != 0.5L || cmath_exponent != 4)
        return 57;
    long double cmath_integral = 0.0L;
    if (std::modf(1.25L, &cmath_integral) != 0.25L || cmath_integral != 1.0L)
        return 57;
    // ---- 58: std::set and std::multiset ----
    {
        std::set<int> stl_set;
        auto stl_r1 = stl_set.insert(3);
        if (!stl_r1.second || *stl_r1.first != 3) return 58;
        auto stl_r2 = stl_set.insert(1);
        if (!stl_r2.second || *stl_r2.first != 1) return 58;
        auto stl_r3 = stl_set.insert(3);
        if (stl_r3.second || *stl_r3.first != 3) return 58;
        stl_set.insert(2);
        stl_set.insert(4);
        if (stl_set.size() != 4 || !stl_set.contains(2) || stl_set.contains(9)) return 58;
        if (stl_set.count(3) != 1 || stl_set.count(5) != 0) return 58;
        auto stl_set_find = stl_set.find(2);
        if (stl_set_find == stl_set.end() || *stl_set_find != 2) return 58;
        if (stl_set.find(8) != stl_set.end()) return 58;
        if (stl_set.lower_bound(2) != stl_set_find) return 58;
        if (stl_set.lower_bound(5) != stl_set.end()) return 58;
        if (*stl_set.upper_bound(2) != 3) return 58;
        if (stl_set.upper_bound(4) != stl_set.end()) return 58;
        if (stl_set.erase(3) != 1 || stl_set.erase(3) != 0) return 58;
        int stl_set_exp = 0;
        const int stl_set_want[3] = {1, 2, 4};
        for (int stl_v : stl_set) {
            if (stl_v != stl_set_want[stl_set_exp++]) return 58;
        }
        if (stl_set_exp != 3) return 58;
        std::set<int> stl_set_init{4, 4, 1, 2, 3};
        if (stl_set_init.size() != 4) return 58;
        int stl_set_i2 = 0;
        const int stl_set_want2[4] = {1, 2, 3, 4};
        for (int stl_v : stl_set_init) {
            if (stl_v != stl_set_want2[stl_set_i2++]) return 58;
        }
        if (stl_set_i2 != 4) return 58;

        std::multiset<int> stl_ms;
        stl_ms.insert(5);
        stl_ms.insert(2);
        stl_ms.insert(5);
        stl_ms.insert(5);
        if (stl_ms.size() != 4 || stl_ms.count(5) != 3 || stl_ms.count(7) != 0) return 58;
        auto stl_ms_range = stl_ms.equal_range(5);
        int stl_ms_n = 0;
        for (auto stl_it = stl_ms_range.first; stl_it != stl_ms_range.second; ++stl_it) {
            if (*stl_it != 5) return 58;
            ++stl_ms_n;
        }
        if (stl_ms_n != 3) return 58;
        if (stl_ms.erase(5) != 3) return 58;
        if (stl_ms.size() != 1 || stl_ms.count(5) != 0 || stl_ms.count(2) != 1) return 58;
        if (stl_ms.erase(9) != 0) return 58;
    }

    // ---- 59: std::deque ----
    {
        std::deque<int> stl_dq;
        stl_dq.push_back(2);
        stl_dq.push_front(1);
        stl_dq.emplace_back(4);
        stl_dq.emplace_front(0);
        if (stl_dq.size() != 4 || stl_dq.front() != 0 || stl_dq.back() != 4) return 59;
        const int stl_dq_want[4] = {0, 1, 2, 4};
        for (std::size_t stl_i = 0; stl_i < 4; ++stl_i) {
            if (stl_dq[stl_i] != stl_dq_want[stl_i]) return 59;
        }
        int stl_dq_i = 0;
        for (int stl_v : stl_dq) {
            if (stl_v != stl_dq_want[stl_dq_i++]) return 59;
        }
        if (stl_dq_i != 4) return 59;
        stl_dq.pop_front();
        stl_dq.pop_back();
        if (stl_dq.size() != 2 || stl_dq.front() != 1 || stl_dq.back() != 2) return 59;
        std::deque<int> stl_dq_copy(stl_dq);
        if (stl_dq_copy != stl_dq || !(stl_dq_copy == stl_dq)) return 59;
        stl_dq_copy.push_back(3);
        if (stl_dq_copy == stl_dq || !(stl_dq_copy != stl_dq)) return 59;
        std::deque<int> stl_dq_moved(std::move(stl_dq_copy));
        if (stl_dq_moved.size() != 3 || stl_dq_moved[0] != 1 || stl_dq_moved[2] != 3) return 59;
        stl_dq_copy.clear();
        if (!stl_dq_copy.empty() || stl_dq_copy.size() != 0) return 59;
        stl_dq_copy.push_back(9);
        if (stl_dq_copy.front() != 9) return 59;
        stl_dq.clear();
        if (!stl_dq.empty() || stl_dq.size() != 0) return 59;
    }

    // ---- 60: std::list ----
    {
        std::list<int> stl_list;
        stl_list.push_back(2);
        stl_list.push_front(1);
        stl_list.emplace_back(4);
        stl_list.emplace_front(0); // 0, 1, 2, 4
        if (stl_list.size() != 4 || stl_list.empty() || stl_list.front() != 0 || stl_list.back() != 4) return 60;
        auto stl_it = stl_list.begin();
        if (*stl_it != 0) return 60;
        ++stl_it;
        if (*stl_it != 1) return 60;
        --stl_it;
        if (*stl_it != 0 || stl_it == stl_list.end() || !(stl_it != stl_list.end())) return 60;
        auto stl_mid = stl_list.begin();
        ++stl_mid;
        ++stl_mid; // 2
        auto stl_ins = stl_list.insert(stl_mid, 7); // 0,1,7,2,4
        if (*stl_ins != 7 || stl_list.size() != 5) return 60;
        auto stl_after = std::next(stl_ins);
        if (*stl_after != 2) return 60;
        auto stl_erased_next = stl_list.erase(stl_ins); // 0,1,2,4
        if (*stl_erased_next != 2 || stl_list.size() != 4) return 60;
        auto stl_first = stl_list.begin();
        auto stl_last = std::next(stl_first, 2);
        auto stl_after_range = stl_list.erase(stl_first, stl_last); // 2,4
        if (*stl_after_range != 2 || stl_list.size() != 2) return 60;
        stl_list.push_back(2);
        stl_list.push_back(5);
        stl_list.push_back(2); // 2,4,2,5,2
        stl_list.remove(2);    // 4,5
        if (stl_list.size() != 2 || stl_list.front() != 4 || stl_list.back() != 5) return 60;
        stl_list.push_back(6);
        stl_list.push_back(7); // 4,5,6,7
        stl_list.remove_if([](int v) { return v % 2 == 0; }); // 5,7
        if (stl_list.size() != 2 || stl_list.front() != 5 || stl_list.back() != 7) return 60;
        stl_list.reverse(); // 7,5
        if (stl_list.front() != 7 || stl_list.back() != 5) return 60;
        stl_list.push_back(3);
        stl_list.push_back(9); // 7,5,3,9
        stl_list.sort();       // 3,5,7,9
        {
            int stl_sum = 0;
            const int stl_want[4] = {3, 5, 7, 9};
            int stl_i = 0;
            for (int stl_v : stl_list) {
                if (stl_v != stl_want[stl_i++]) return 60;
                stl_sum += stl_v;
            }
            if (stl_i != 4 || stl_sum != 24) return 60;
        }
        stl_list.sort(std::greater<int>()); // 9,7,5,3
        {
            const int stl_want[4] = {9, 7, 5, 3};
            int stl_i = 0;
            for (int stl_v : stl_list) {
                if (stl_v != stl_want[stl_i++]) return 60;
            }
            if (stl_i != 4) return 60;
        }
        stl_list.push_back(3);
        stl_list.push_back(3); // 9,7,5,3,3,3
        stl_list.unique();     // 9,7,5,3
        if (stl_list.size() != 4 || stl_list.front() != 9 || stl_list.back() != 3) return 60;
        std::list<int> stl_list_copy(stl_list);
        {
            auto stl_c = stl_list_copy.begin();
            for (int stl_v : stl_list) {
                if (stl_c == stl_list_copy.end() || *stl_c != stl_v) return 60;
                ++stl_c;
            }
            if (stl_c != stl_list_copy.end()) return 60;
        }
        std::list<int> stl_list_move(std::move(stl_list_copy));
        if (stl_list_move.size() != 4 || stl_list_move.front() != 9 || stl_list_move.back() != 3) return 60;
        stl_list_copy.clear();
        if (!stl_list_copy.empty() || stl_list_copy.size() != 0) return 60;
        stl_list_copy.push_back(8);
        if (stl_list_copy.front() != 8 || stl_list_copy.size() != 1) return 60;
        stl_list_move.clear();
        if (!stl_list_move.empty() || stl_list_move.size() != 0) return 60;

        std::list<std::string> stl_slist;
        stl_slist.push_back("beta");
        stl_slist.emplace_back("gamma");
        stl_slist.push_front("alpha");
        stl_slist.emplace_front("zero"); // zero, alpha, beta, gamma
        if (stl_slist.size() != 4 || stl_slist.front() != "zero" || stl_slist.back() != "gamma") return 60;
        auto stl_sit = stl_slist.begin();
        if (stl_sit->size() != 4 || *stl_sit != "zero") return 60;
        ++stl_sit;
        if (stl_sit->size() != 5 || *stl_sit != "alpha") return 60;
        std::list<std::string> stl_slist_copy(stl_slist);
        if (stl_slist_copy.size() != 4 || stl_slist_copy.front() != "zero" || stl_slist_copy.back() != "gamma") return 60;
        std::list<std::string> stl_slist_move(std::move(stl_slist_copy));
        if (stl_slist_move.size() != 4 || stl_slist_move.front() != "zero" || stl_slist_move.back() != "gamma") return 60;
        stl_slist_copy.clear();
        if (!stl_slist_copy.empty()) return 60;
        stl_slist.clear();
        if (!stl_slist.empty()) return 60;
    }

    // ---- 61: std::queue, std::stack and std::priority_queue ----
    {
        std::queue<int> stl_q;
        if (!stl_q.empty() || stl_q.size() != 0) return 61;
        stl_q.push(1);
        stl_q.push(2);
        stl_q.emplace(3);
        if (stl_q.size() != 3 || stl_q.front() != 1 || stl_q.back() != 3) return 61;
        stl_q.pop();
        if (stl_q.front() != 2 || stl_q.size() != 2) return 61;
        stl_q.pop();
        if (stl_q.front() != 3 || stl_q.back() != 3) return 61;
        stl_q.pop();
        if (!stl_q.empty() || stl_q.size() != 0) return 61;
        std::queue<int, std::deque<int>> stl_q2;
        stl_q2.push(5);
        stl_q2.push(6);
        if (stl_q2.front() != 5 || stl_q2.back() != 6 || stl_q2.size() != 2) return 61;

        std::stack<int> stl_st;
        if (!stl_st.empty() || stl_st.size() != 0) return 61;
        stl_st.push(1);
        stl_st.push(2);
        stl_st.emplace(3);
        if (stl_st.size() != 3 || stl_st.top() != 3) return 61;
        stl_st.pop();
        if (stl_st.top() != 2 || stl_st.size() != 2) return 61;
        stl_st.pop();
        if (stl_st.top() != 1) return 61;
        stl_st.pop();
        if (!stl_st.empty() || stl_st.size() != 0) return 61;

        std::priority_queue<int> stl_pq;
        if (!stl_pq.empty() || stl_pq.size() != 0) return 61;
        stl_pq.push(3);
        stl_pq.push(1);
        stl_pq.push(5);
        stl_pq.push(2);
        stl_pq.emplace(4);
        const int stl_pq_want[5] = {5, 4, 3, 2, 1};
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_pq.empty() || stl_pq.top() != stl_pq_want[stl_i] || stl_pq.size() != static_cast<std::size_t>(5 - stl_i)) return 61;
            stl_pq.pop();
        }
        if (!stl_pq.empty()) return 61;

        std::priority_queue<int, std::vector<int>, std::greater<int>> stl_minq;
        stl_minq.push(3);
        stl_minq.push(1);
        stl_minq.push(2);
        if (stl_minq.top() != 1 || stl_minq.size() != 3) return 61;
        stl_minq.pop();
        if (stl_minq.top() != 2) return 61;
        stl_minq.pop();
        if (stl_minq.top() != 3 || stl_minq.size() != 1) return 61;
        stl_minq.pop();
        if (!stl_minq.empty()) return 61;
    }

    // ---- 62: std::bitset ----
    {
        std::bitset<8> stl_b0;
        if (stl_b0.any() || !stl_b0.none() || stl_b0.count() != 0) return 62;
        if (stl_b0.to_ullong() != 0ULL || stl_b0.to_string() != std::string("00000000")) return 62;
        std::bitset<8> stl_b(0xA5ULL);
        if (stl_b.count() != 4 || !stl_b.test(0) || stl_b.test(1) || !stl_b.test(7)) return 62;
        if (!stl_b[0] || stl_b[1] || !stl_b[7]) return 62;
        if (stl_b.to_ullong() != 0xA5ULL) return 62;
        if (stl_b.to_string()[0] != '1' || stl_b.to_string()[1] != '0' || stl_b.to_string()[7] != '1') return 62;
        stl_b.set(1);
        if (!stl_b.test(1) || stl_b.count() != 5) return 62;
        stl_b.reset(7);
        if (stl_b.test(7) || stl_b.count() != 4) return 62;
        stl_b.flip(0);
        if (stl_b.test(0) || stl_b.count() != 3) return 62;
        stl_b[0] = true;
        if (!stl_b.test(0) || stl_b.count() != 4) return 62;
        stl_b[0] = false;
        if (stl_b.test(0) || stl_b.count() != 3) return 62;
        stl_b.flip();
        if (stl_b.count() != 5) return 62;

        std::bitset<8> stl_x(0x0FULL);
        std::bitset<8> stl_y(0x33ULL);
        if ((stl_x & stl_y).to_ullong() != 0x03ULL) return 62;
        if ((stl_x | stl_y).to_ullong() != 0x3FULL) return 62;
        if ((stl_x ^ stl_y).to_ullong() != 0x3CULL) return 62;
        if ((~stl_x).to_ullong() != 0xF0ULL) return 62;
        std::bitset<8> stl_sh(0x81ULL);
        stl_sh <<= 1;
        if (stl_sh.to_ullong() != 0x02ULL) return 62;
        stl_sh >>= 1;
        if (stl_sh.to_ullong() != 0x01ULL) return 62;
        std::bitset<8> stl_eq1(0x5AULL);
        std::bitset<8> stl_eq2(0x5AULL);
        if (!(stl_eq1 == stl_eq2) || stl_eq1 != stl_eq2) return 62;
        stl_eq2.set(0);
        if (stl_eq1 == stl_eq2 || !(stl_eq1 != stl_eq2)) return 62;

        std::bitset<70> stl_big;
        if (stl_big.any() || stl_big.none() != true || stl_big.count() != 0) return 62;
        if (stl_big.to_ullong() != 0ULL) return 62;
        stl_big.set(0);
        stl_big.set(35);
        stl_big.set(69);
        if (stl_big.count() != 3 || !stl_big.test(35) || !stl_big.test(69) || stl_big.test(68) || !stl_big[69]) return 62;
        if (stl_big.to_string().size() != 70 || stl_big.to_string()[0] != '1' || stl_big.to_string()[69] != '1'
            || stl_big.to_string()[35] != '0')
            return 62;
        stl_big.reset(69);
        if (stl_big.count() != 2 || stl_big.test(69)) return 62;
        if (stl_big.to_ullong() != (1ULL | (1ULL << 35))) return 62;
        std::bitset<70> stl_big_shift = stl_big;
        stl_big_shift <<= 30; // bits 0->30, 35->65
        if (stl_big_shift.count() != 2 || !stl_big_shift.test(30) || !stl_big_shift.test(65) || stl_big_shift.test(35)) return 62;
        stl_big_shift >>= 65; // bit 65->0, bit 30 dropped
        if (stl_big_shift.count() != 1 || !stl_big_shift.test(0) || stl_big_shift.test(35)) return 62;
        std::bitset<70> stl_big_flip;
        stl_big_flip.set(69);
        stl_big_flip.flip(69);
        if (stl_big_flip.any()) return 62;
    }

    // ---- 63: <numeric> algorithms and std::iota ----
    {
        const int stl_nums[5] = {1, 2, 3, 4, 5};
        if (std::accumulate(stl_nums, stl_nums + 5, 100) != 115) return 63;
        if (std::accumulate(stl_nums, stl_nums + 5, 0) != 15) return 63;
        if (std::accumulate(stl_nums, stl_nums + 5, 1, [](int a, int b) { return a * b; }) != 120) return 63;
        if (std::inner_product(stl_nums, stl_nums + 5, stl_nums, 0) != 55) return 63;
        if (std::inner_product(stl_nums, stl_nums + 5, stl_nums, 100, [](int a, int b) { return a + b; },
                               [](int a, int b) { return a * b; }) != 155)
            return 63;

        int stl_ps[5] = {0, 0, 0, 0, 0};
        std::partial_sum(stl_nums, stl_nums + 5, stl_ps);
        const int stl_ps_want[5] = {1, 3, 6, 10, 15};
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_ps[stl_i] != stl_ps_want[stl_i]) return 63;
        }
        int stl_ps_op[5] = {0, 0, 0, 0, 0};
        std::partial_sum(stl_nums, stl_nums + 5, stl_ps_op, [](int a, int b) { return a - b; });
        const int stl_ps_op_want[5] = {1, -1, -4, -8, -13};
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_ps_op[stl_i] != stl_ps_op_want[stl_i]) return 63;
        }

        int stl_ad[5] = {0, 0, 0, 0, 0};
        std::adjacent_difference(stl_nums, stl_nums + 5, stl_ad);
        const int stl_ad_want[5] = {1, 1, 1, 1, 1};
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_ad[stl_i] != stl_ad_want[stl_i]) return 63;
        }
        int stl_ad_op[5] = {0, 0, 0, 0, 0};
        std::adjacent_difference(stl_nums, stl_nums + 5, stl_ad_op, [](int a, int b) { return a + b; });
        const int stl_ad_op_want[5] = {1, 3, 5, 7, 9};
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_ad_op[stl_i] != stl_ad_op_want[stl_i]) return 63;
        }

        if (std::reduce(stl_nums, stl_nums + 5) != 15) return 63;
        if (std::reduce(stl_nums, stl_nums + 5, 10, [](int a, int b) { return a + b; }) != 25) return 63;
        if (std::transform_reduce(stl_nums, stl_nums + 5, 0, [](int a, int b) { return a + b; },
                                  [](int x) { return x * x; }) != 55)
            return 63;
        if (std::transform_reduce(stl_nums, stl_nums + 5, stl_nums, 0, [](int a, int b) { return a + b; },
                                  [](int a, int b) { return a * b; }) != 55)
            return 63;

        int stl_is[5] = {0, 0, 0, 0, 0};
        std::inclusive_scan(stl_nums, stl_nums + 5, stl_is);
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_is[stl_i] != stl_ps_want[stl_i]) return 63;
        }
        int stl_es[5] = {0, 0, 0, 0, 0};
        std::exclusive_scan(stl_nums, stl_nums + 5, stl_es, 0);
        const int stl_es_want[5] = {0, 1, 3, 6, 10};
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_es[stl_i] != stl_es_want[stl_i]) return 63;
        }
        int stl_es_op[5] = {0, 0, 0, 0, 0};
        std::exclusive_scan(stl_nums, stl_nums + 5, stl_es_op, 100, [](int a, int b) { return a + b; });
        if (stl_es_op[0] != 100 || stl_es_op[1] != 101 || stl_es_op[4] != 110) return 63;

        if (std::gcd(12, 18) != 6 || std::gcd(-12, 18) != 6 || std::gcd(12, -18) != 6) return 63;
        if (std::gcd(0, 5) != 5 || std::gcd(5, 0) != 5 || std::gcd(0, 0) != 0) return 63;
        if (std::lcm(4, 6) != 12 || std::lcm(-4, 6) != 12 || std::lcm(4, -6) != 12) return 63;
        if (std::lcm(0, 5) != 0 || std::lcm(5, 0) != 0 || std::lcm(0, 0) != 0) return 63;
        if (std::midpoint(2, 4) != 3 || std::midpoint(4, 4) != 4 || std::midpoint(0, 10) != 5) return 63;

        int stl_iota[5] = {0, 0, 0, 0, 0};
        std::iota(stl_iota, stl_iota + 5, -2);
        const int stl_iota_want[5] = {-2, -1, 0, 1, 2};
        for (int stl_i = 0; stl_i < 5; ++stl_i) {
            if (stl_iota[stl_i] != stl_iota_want[stl_i]) return 63;
        }
    }

    // ---- 64: <iterator>, <limits>, <exception>/<stdexcept> ----
    {
        int stl_arr[4] = {10, 20, 30, 40};
        std::vector<int> stl_vec{1, 2, 3};
        std::array<int, 2> stl_stdarr{{7, 8}};
        std::vector<int> stl_empty_vec;
        if (std::begin(stl_arr) != stl_arr || std::end(stl_arr) != stl_arr + 4) return 64;
        if (std::size(stl_arr) != 4 || std::empty(stl_arr) || std::data(stl_arr) != stl_arr) return 64;
        if (std::size(stl_vec) != 3 || std::empty(stl_vec)) return 64;
        if (std::begin(stl_vec) != stl_vec.begin() || std::end(stl_vec) != stl_vec.end()) return 64;
        if (std::data(stl_vec) == nullptr || std::data(stl_vec)[0] != 1 || std::data(stl_vec)[2] != 3) return 64;
        if (std::size(stl_stdarr) != 2 || std::empty(stl_stdarr) || std::data(stl_stdarr) != stl_stdarr.data()) return 64;
        if (std::begin(stl_stdarr) != stl_stdarr.begin() || std::end(stl_stdarr) != stl_stdarr.end()) return 64;
        if (*std::data(stl_stdarr) != 7) return 64;
        if (std::size(stl_empty_vec) != 0 || !std::empty(stl_empty_vec)) return 64;

        int* stl_p = stl_arr;
        std::advance(stl_p, 2);
        if (stl_p != stl_arr + 2 || *stl_p != 30) return 64;
        if (std::distance(stl_arr, stl_p) != 2) return 64;
        if (std::distance(stl_p, stl_arr) != -2) return 64;
        int* stl_nx = std::next(stl_arr);
        if (stl_nx != stl_arr + 1 || *stl_nx != 20) return 64;
        int* stl_nx3 = std::next(stl_arr, 3);
        if (stl_nx3 != stl_arr + 3 || *stl_nx3 != 40) return 64;
        int* stl_pv = std::prev(stl_arr + 3);
        if (stl_pv != stl_arr + 2 || *stl_pv != 30) return 64;
        int* stl_pv2 = std::prev(stl_arr + 3, 2);
        if (stl_pv2 != stl_arr + 1) return 64;
        std::deque<int> stl_idq;
        stl_idq.push_back(1);
        stl_idq.push_back(2);
        stl_idq.push_back(3);
        if (std::distance(stl_idq.begin(), stl_idq.end()) != 3) return 64;
        static_assert(std::is_same<std::iterator_traits<int*>::value_type, int>::value, "iterator_traits value_type");
        static_assert(std::is_integral<std::iterator_traits<int*>::difference_type>::value, "iterator_traits difference_type");
        static_assert(std::is_same<std::iterator_traits<int*>::iterator_category, std::random_access_iterator_tag>::value,
                      "iterator_traits iterator_category");

        if (std::numeric_limits<int>::min() != INT_MIN || std::numeric_limits<int>::max() != INT_MAX) return 64;
        if (std::numeric_limits<int>::digits != 31 || !std::numeric_limits<int>::is_signed
            || !std::numeric_limits<int>::is_integer || !std::numeric_limits<int>::is_specialized)
            return 64;
        if (std::numeric_limits<unsigned>::is_signed || std::numeric_limits<unsigned>::min() != 0u
            || std::numeric_limits<unsigned>::max() != UINT_MAX)
            return 64;
        if (std::numeric_limits<bool>::min() != false || std::numeric_limits<bool>::max() != true) return 64;
        if (!std::numeric_limits<bool>::is_specialized || !std::numeric_limits<bool>::is_integer) return 64;
        if (std::numeric_limits<long long>::digits != 63 || !std::numeric_limits<long long>::is_specialized
            || !std::numeric_limits<long long>::is_signed)
            return 64;
        if (!std::numeric_limits<double>::is_specialized || std::numeric_limits<double>::is_integer) return 64;
        if (!std::numeric_limits<float>::is_specialized || std::numeric_limits<float>::is_integer) return 64;
        if (!(std::numeric_limits<double>::epsilon() > 0) || !(std::numeric_limits<double>::max() > std::numeric_limits<double>::min())) return 64;
        if (!(std::numeric_limits<float>::epsilon() > 0) || !(std::numeric_limits<float>::max() > std::numeric_limits<float>::min())) return 64;
        if (std::numeric_limits<float>::digits != 24 || std::numeric_limits<float>::digits10 != 6) return 64;
        if (std::numeric_limits<double>::digits != 53 || std::numeric_limits<double>::digits10 != 15) return 64;
        if (std::numeric_limits<double>::lowest() != -std::numeric_limits<double>::max()) return 64;
        if (std::numeric_limits<float>::lowest() != -std::numeric_limits<float>::max()) return 64;

        std::exception stl_ex;
        if (stl_ex.what() == nullptr) return 64;
        std::runtime_error stl_re("boom");
        if (stl_re.what() == nullptr || std::string(stl_re.what()) != "boom") return 64;
        std::out_of_range stl_oor(std::string("range"));
        if (stl_oor.what() == nullptr || std::string(stl_oor.what()) != "range") return 64;
        std::logic_error stl_le("logic");
        if (stl_le.what() == nullptr || std::string(stl_le.what()) != "logic") return 64;
        static_assert(std::is_base_of<std::exception, std::logic_error>::value, "logic_error derives from exception");
        static_assert(std::is_base_of<std::logic_error, std::out_of_range>::value, "out_of_range derives from logic_error");
        static_assert(std::is_base_of<std::exception, std::runtime_error>::value, "runtime_error derives from exception");
    }

    std::cout << "cpp-sdk stl containers: set, multiset, deque, list, bitset, adapters, numeric, iterator and limits\n";
    std::cout << "cpp-sdk cmath: float and long double overloads\n";
    return 0;
}

#endif
