#ifndef ORBITA_CXX_STL_PROBE_H
#define ORBITA_CXX_STL_PROBE_H

#include <algorithm>
#include <array>
#include <initializer_list>
#include <memory>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

static_assert(std::is_integral<int>::value, "type_traits integral");
static_assert(!std::is_integral<float>::value, "type_traits floating");
static_assert(std::is_same<int, int>::value, "type_traits identity");
static_assert(std::is_same<std::remove_reference<int &>::type, int>::value,
              "type_traits reference");

static int cxx_stl_probe(void) {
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
    return 0;
}

#endif
