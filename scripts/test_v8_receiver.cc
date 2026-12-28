// Offline host test: g++ -std=c++20 -Wall -Wextra -Werror scripts/test_v8_receiver.cc -o /tmp/test-v8-receiver
#include "fixtures/elf/v8-api-receiver.h"
#include "fixtures/elf/v8-api-misses.h"
#include <cassert>
#include <climits>
#include <string>
#include <vector>

using Clue = orbita::ApiReceiver;
using View = std::string_view;
using Source = std::u16string_view;
static_assert(Clue::count == 97);

static unsigned read(Source source, View key, int position) {
    int calls = 0;
    auto code = Clue::classify(key, int(source.size()), position,
        [&](int begin, int size, std::uint16_t *out) {
            assert(++calls == 1);
            assert(begin >= 0 && size > 0 && size <= 192);
            assert(begin + size <= int(source.size()));
            assert(begin <= position && position - begin <= 128);
            assert(begin + size > position && begin + size - position <= 64);
            std::copy_n(source.data() + begin, size, out);
        });
    assert(code < Clue::count);
    return code;
}

// '#' marks GetStartPosition, never an actual character in the input.
static unsigned at(std::u16string source, View key = "length") {
    const auto pos = source.find(u'#');
    assert(pos != Source::npos);
    source.erase(pos, 1);
    return read(source, key, int(pos));
}

using Ids = std::vector<unsigned>;
static Ids nearby(std::u16string source, bool caller = false, unsigned slot = 0,
                  unsigned next_slot = 0) {
    const auto pos = source.find(u'#');
    assert(pos != Source::npos);
    source.erase(pos, 1);
    Ids ids;
    int calls = 0;
    const auto next = orbita::ApiMisses::scan(int(source.size()), int(pos), caller,
        [&](int start, int size, std::uint16_t *out) {
            assert(++calls == 1 && start >= 0 && size > 0);
            assert(start + size <= int(source.size()));
            assert(start <= int(pos) && int(pos) - start <= 256);
            assert(start + size - int(pos) <= (caller ? 192 : 0));
            std::copy_n(source.data() + start, size, out);
        }, [&](unsigned id) {
            assert(id >= 1 && id <= 320);
            ids.push_back(id);
        }, slot);
    assert(next == next_slot);
    return ids;
}

static void test_nearby() {
    unsigned code = 0;
    for (View name : orbita::api_names) {
        ++code;
        assert(orbita::api_id(name) == code);
        const std::u16string token(name.begin(), name.end());
        const Ids expected = code <= 320 ? Ids{code} : Ids{};
        assert(nearby(u"x=w." + token + u";x.#prototype") == expected);
        assert(nearby(u"#f(g[ '" + token + u"' ])", true) == expected);
        assert(nearby(u"const k='" + token + u"';x=self[k];x.#prototype") == expected);
        assert(nearby(u"#f(1,'" + token + u"')", true, 2) == expected);
    }
    // Recover interfaces passed after nested calls without crossing the
    // outer closing parenthesis, even across comments and string literals.
    assert(nearby(u"#f(g(1,2), {}, window.XPathResult), w.AudioData", true) == Ids{320});
    assert(nearby(u"#f(')', [1,2], /* ) */ h(w.AudioContext), w.XPathResult)", true) ==
           Ids({11, 320}));
    assert(nearby(u"#f([]), w.AudioData", true).empty());
    assert(nearby(u"#f([1), w.AudioData", true).empty());
    assert(nearby(u"#" + std::u16string(256, u'('), true).empty());
    // A simple declaration is used as a subscript on a global, without
    // another use of that local. A coincidental string never suffices.
    assert(nearby(u"const k='XPathResult', a=window[k]; a.#prototype") == Ids{320});
    assert(nearby(u"var a = \"XPathResult\"; var x = self [ a ]; x.#prototype") == Ids{320});
    assert(nearby(u"let w='AudioContext'; let x=window[w]; x.#prototype") == Ids{11});
    assert(nearby(u"let k='XPathResult'; k='other'; let x=window[k]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'+s; let x=window[k]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'; let x=window[k+1]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'; let x=obj.window[k]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'; let x=other[k]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'; { let x=window[k]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'; let x=window[other]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'; let x=window[k\u00e9]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResultX'; let x=window[k]; x.#prototype").empty());
    assert(nearby(u"const k='prototype'; let x=window[k]; x.#prototype").empty());
    // No argument spelling is carried from the callee. Only inspect a
    // whole literal at that parameter's position in the next call.
    assert(nearby(u"function f(a){var x=globalThis[a]; x.#prototype", false, 0, 1).empty());
    assert(nearby(u"function f(v, k){let x=self[k]; x.#prototype", false, 0, 2).empty());
    assert(nearby(u"const f=(i,w)=>{let x=window[w]; x.#prototype", false, 0, 2).empty());
    assert(nearby(u"const f=k=>{let x=window[k]; x.#prototype", false, 0, 1).empty());
    assert(nearby(u"function f(k){k='other';let x=self[k]; x.#prototype").empty());
    assert(nearby(u"if (k){let x=self[k]; x.#prototype").empty());
    assert(nearby(u"function f(k){let x=other[k]; x.#prototype").empty());
    assert(nearby(u"function f(k){let x=window[k+s]; x.#prototype").empty());
    assert(nearby(u"const k='XPathResult'; #f(window[k])", true) == Ids{320});
    assert(nearby(u"function g(k){#f(globalThis[k])", true, 0, 1).empty());
    assert(nearby(u"function g(k){#f(k++,globalThis[k])", true).empty());
    assert(nearby(u"#f('XPathResult', 'AudioData')", true, 1) == Ids{320});
    assert(nearby(u"#f(g(',',[1,2]), 'XPathResult')", true, 2) == Ids{320});
    assert(nearby(u"#f('XPathResult', 'private')", true, 2).empty());
    assert(nearby(u"#f('XPathResult')", true).empty());
    assert(nearby(u"#f('XPathResult'+suffix)", true, 1).empty());
    assert(nearby(u"#f('XPathResult\\x00')", true, 1).empty());
    assert(nearby(u"#f('XPathResult", true, 1).empty());
    assert(nearby(u"#f('XPathResult'); f('AudioData')", true, 2).empty());
    assert(nearby(u"let x; x.#prototype;w.XPathResult").empty());
    assert(nearby(u"let a=w.AudioContext,b=w.XPathResult;a.#prototype") == Ids({320, 11}));
    assert(nearby(u"let a=w.XPathResult; #f(w.AudioContext,a); w.AudioData", true)
           == Ids({11, 320}));
    assert(nearby(u"let a=w.XPathResult;{x.#prototype").empty());
    assert(nearby(u"'😀';let a=w . XPathResult ;a.#prototype") == Ids{320});
    assert(nearby(u"let a=w.XPathResult\u00e9;a.#prototype").empty());
    assert(nearby(u"let a=w.\u0158PathResult;a.#prototype").empty());
    assert(nearby(u"let a=w.XPathResult\\u0061;a.#prototype").empty());
    assert(nearby(u"let a=w['XPathResult'+suffix];a.#prototype").empty());
    assert(nearby(u"let a=w[XPathResult];a.#prototype").empty());
    assert(nearby(u"let a=w.private.XPathResultX;a.#prototype").empty());
    assert(nearby(u"let a=w['XPathResult'];a.#prototype") == Ids{320});
    assert(nearby(u"// w.XPathResult\n /* w.AudioContext */ a.#prototype").empty());
    assert(nearby(u"'w.XPathResult '; `w.AudioContext `;a.#prototype").empty());
    assert(nearby(u"#f('w.XPathResult ',/* w.AudioContext */w.HTMLButtonElement)", true)
           == Ids{91});
    assert(nearby(u"let a=w.XPathResult;" + std::u16string(256, u' ') + u"a.#prototype").empty());
    assert(nearby(u"#f(" + std::u16string(177, u' ') + u"w.XPathResultX)", true).empty());
    auto never = [](int, int, std::uint16_t *) { assert(false); };
    auto unknown = [](unsigned) { assert(false); };
    for (const int pos : {INT_MIN, -1, 10, INT_MAX})
        orbita::ApiMisses::scan(10, pos, true, never, unknown);
    orbita::ApiMisses::scan(INT_MAX, INT_MAX - 1, true,
        [](int start, int size, std::uint16_t *out) {
            assert(start == INT_MAX - 257 && size == 257);
            std::fill_n(out, size, 0);
        }, unknown);
}

int main() {
    test_nearby();
    // Exhaust the closed vocabulary. A bare variable with the spelling of
    // a member is still an identifier. No private name becomes a wire value.
    unsigned code = std::size(Clue::shapes);
    for (View name : Clue::globals) {
        std::u16string token(name.begin(), name.end());
        assert(at(token + u".#length") == code);
        assert(at(u"x." + token + u"#.length;") == code++);
    }
    for (View name : Clue::members) {
        std::u16string token(name.begin(), name.end());
        assert(at(u"x." + token + u".#length") == code);
        assert(at(u"x." + token + u"#[0]", "0") == code++);
        assert(at(token + u".#length") == (name.size() <= 3 ? 1u : 2u));
    }
    assert(code == Clue::count);
    assert(at(u"a.#q", "q") == 1);
    assert(at(u"return $z9 . #privateName;", "privateName") == 1);
    assert(at(u"longName.#length") == 2);
    assert(at(u"a.privateName.#length") == 3);
    assert(at(u"a[privateName].#length") == 4);
    assert(at(u"a[8492].#length") == 4);
    assert(at(u"f(a).#length") == 5);
    assert(at(u"(a).#length") == 5);
    assert(at(u"navigator.plugins.#length") == 37);
    assert(at(u"navigator.plugins #. \nlength;") == 37);
    assert(at(u"navigator.plugins#[ 'length' ]") == 37);
    assert(at(u"navigator.plugins[#\"length\"]") == 37);
    assert(at(u"navigator.plugins[#14]", "14") == 37);
    assert(at(u"navigator.plugins#[0]", "0") == 37);
    assert(at(u"navigator.plugins.#unknown", "unknown") == 37);
    assert(at(u"navigator.plugins.length;x.#length") == 1);
    assert(at(u"navigator.plugins.length;x.unknown.#length") == 3);
    assert(at(u"navigator.notplugins.#length") == 3);
    assert(at(u"navigator.Plugins.#length") == 3);
    assert(at(u"navigator.plugins2.#length") == 3);
    assert(at(u"x.unknown.#length; navigator.plugins.length") == 3);
    assert(at(u"\U0001f642; \r\n navigator . plugins . #length") == 37);
    assert(at(u"navigator.\u0170lugins.#length") == 0);
    assert(at(u"navigator.\u00e9plugins.#length") == 0);
    assert(at(u"navigator.plugins.#length\u00e9") == 0);
    assert(at(u"navigator.plugins.#length\\u0061") == 0);
    assert(at(u"navigator.plugins.#lengthy") == 0);
    assert(at(u"navigator.plugins.#length$") == 0);
    assert(at(u"navigator.plugins.#length", "other") == 0);
    assert(at(u"navigator.plugins.le#ngth") == 0);
    assert(at(u"navigator.plugins?.#length") == 0);
    assert(at(u"navigator.plugins#[length]") == 0);
    assert(at(u"navigator.plugins#[1]", "0") == 0);
    assert(at(u"navigator.plugins#['lengthx']") == 0);
    assert(at(u"navigator.plugins#['length'+suffix]") == 0);
    assert(at(u"navigator.plugins#['length'") == 0);
    assert(at(u"navigator.plugins#['length\"]") == 0);
    assert(at(u"navigator.plugins#[0+1]", "0") == 0);
    assert(at(u"navigator.plugins./*x*/#length") == 0);
    assert(at(u"navigator.plugins./* #length */x") == 0);
    assert(at(u"#throw new TypeError('navigator.plugins.length')") == 0);
    assert(at(u"throw new #TypeError('navigator.plugins.length')") == 0);
    assert(at(u"#length") == 0);
    assert(at(u"x.length#") == 0);

    // Clipping a token at either edge must not convert a suffix into an API.
    assert(at(std::u16string(200, u'a') + u"navigator.#length") == 0);
    assert(at(u"prefix" + std::u16string(117, u' ') + u"navigator.#length") == 10);
    assert(at(u"prefix" + std::u16string(118, u' ') + u"navigator.#length") == 0);
    assert(at(u"x.#" + std::u16string(63, u'x'), std::string(63, 'x')) == 1);
    assert(at(u"x.#" + std::u16string(64, u'x'), std::string(64, 'x')) == 0);
    assert(at(u"x#." + std::u16string(63, u'x') + u"z", std::string(63, 'x')) == 0);
    assert(at(std::u16string(65536, u' ') + u";navigator.plugins.#length;" +
              std::u16string(65536, u' ')) == 37);

    auto never = [](int, int, std::uint16_t *) { assert(false); };
    for (const int position : {INT_MIN, -1, 0, 10, INT_MAX})
        assert(Clue::classify("length", 10, position, never) == 0);
    assert(Clue::classify("length", -1, 1, never) == 0);
    assert(Clue::classify("", 10, 1, never) == 0);
    assert(Clue::classify(View("length\0", 7), 10, 1, never) == 0);
    assert(Clue::classify("length')", 10, 1, never) == 0);
    assert(Clue::classify("length", INT_MAX, INT_MAX - 1,
        [](int first, int size, std::uint16_t *out) {
            assert(first == INT_MAX - 129 && size == 129);
            std::fill_n(out, size, 0);
        }) == 0);
}
