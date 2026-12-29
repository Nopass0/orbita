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

using Alias = orbita::ApiMisses::Alias;
static Alias follow(std::u16string text, Alias incoming = {}) {
    const size_t mark = text.find(u'#');
    assert(mark != Source::npos);
    text.erase(mark, 1);
    size_t end = mark > 4096 ? mark - 4096 : 0;
    auto result = orbita::ApiMisses::follow(int(text.size()), int(mark), incoming,
        [&](int offset, int count, std::uint16_t *out) {
            assert(offset >= 0 && size_t(offset) == end && count > 0 && count <= 256);
            end += count;
            assert(end <= text.size() && end <= mark + (incoming.slot ? 192 : 0));
            std::copy_n(text.data() + offset, count, out);
        });
    assert(result.id <= 320 && !(result.id && result.slot));
    return result;
}

static void test_aliases() {
    const auto gap = std::u16string(500, u' ');
    unsigned id = 0;
    for (View name : orbita::api_names) {
        ++id;
        const auto expected = id <= 320 ? id : 0;
        const std::u16string n(name.begin(), name.end());
        assert(follow(u"const a=window." + n + u";" + gap + u"a.#prototype").id == expected);
        assert(follow(u"let a=self['" + n + u"'];" + gap + u"a#.prototype").id == expected);
        assert(follow(u"const k='" + n + u"';let a=globalThis[k];" + gap + u"a#[0]").id == expected);
    }
    assert(follow(u"'😀';var $x = self.XPathResult; " + gap + u"let z=$x; z.#prototype").id == 320);
    assert(follow(u"const n=window.XPathResult;" + gap + u"const a=n; const b=a; b.#prototype").id == 320);
    assert(follow(u"const w = window; let a = w.XPathResult;" + gap + u"a.#prototype").id == 320);
    assert(follow(u"const a = globalThis.XPathResult; function unrelated(z){return z;}" +
                  gap + u"a.#prototype").id == 320);
    assert(!follow(u"let a=self.XPathResult; if (k) { a=undefined; }" + gap + u"a.#prototype").id);
    assert(!follow(u"let a=window.XPathResult;" + std::u16string(50, u'{') + u"a.#prototype").id);
    auto alias = follow(u"function f(n,k){const x=k;" + gap + u"x.#prototype");
    assert(alias.slot == 2 && !alias.key);
    assert(follow(u"let z=window.XPathResult;" + gap + u"#f(g(',',2),z)", alias).id == 320);
    assert(follow(u"const y=self.AudioContext;" + gap + u"#f({}, y)", alias).id == 11);
    assert(!follow(u"#f(g(), 'XPathResult')", alias).id);
    assert(!follow(u"#f(x, null); g(x, window.XPathResult)", alias).id);
    assert(!follow(u"#f([1), window.XPathResult)", alias).id);
    assert(!follow(u"#f.call(x, window.XPathResult)", alias).id);
    alias = follow(u"const f=(p,k)=>{let a=window[k];" + gap + u"a.#prototype");
    assert(alias.slot == 2 && alias.key);
    assert(follow(u"#f(0, 'XPathResult')", alias).id == 320);
    assert(!follow(u"#f(0, 'XPathResult'+s)", alias).id);
    const auto pair = follow(u"function f(host,key){const C=host[key];" + gap + u"C.#prototype");
    assert(pair.slot == 2 && pair.host_slot == 1 && pair.key && !pair.member);
    assert(follow(u"#f(globalThis, 'XPathResult')", pair).id == 320);
    assert(follow(u"const k='XPathResult';#f(self,k)", pair).id == 320);
    assert(!follow(u"#f({}, 'XPathResult')", pair).id);
    const auto triple = follow(u"function f(a,w,k){const C=w[k];" + gap + u"C.#prototype");
    assert(!follow(u"#f(...a,window,'XPathResult')", triple).id);
    assert(!follow(u"#f(window.fake, 'XPathResult')", pair).id);
    assert(!follow(u"#f(window, 'XPathResult' + user)", pair).id);
    assert(!follow(u"#f(window, 'private')", pair).id);
    assert(!follow(u"function f(h,k){h={};const C=h[k];" + gap + u"C.#prototype").slot);
    assert(!follow(u"function f(h,k){const C=other[k];" + gap + u"C.#prototype").slot);
    assert(!follow(u"function f(h,k){const C=h[k+''];" + gap + u"C.#prototype").slot);
    const auto prop = follow(u"function f(w){const C=w['XPathResult'];" + gap + u"C.#prototype");
    assert(prop.slot == 1 && prop.host_slot == 1 && prop.member == 320);
    assert(follow(u"#f(window)", prop).id == 320 && !follow(u"#f({})", prop).id);
    assert(follow(u"const w=self;const C=w['XPathResult'];" + gap + u"C.#prototype").id == 320);
    assert(!follow(u"const w={};const C=w['XPathResult'];" + gap + u"C.#prototype").id);
    assert(!follow(u"#f(" + std::u16string(99, u'(') + u"x)", alias).id);
    assert(!follow(u"const a=window.XPathResult;" + std::u16string(4096, u' ') + u"a.#prototype").id);
    for (Source bad : {
        u"var a=window.XPathResultX;", u"const a=window.XPathResult\u00e9;",
        u"const a=window.XPathResult||undefined;", u"const a=w.XPathResult;",
        u"const a=obj.window.XPathResult;", u"const a=window['XPathResult'+s];",
        u"const k='XPathResult'; let a=window[k+''];", u"const a=window.private;",
        u"let a=window.XPathResult;a=undefined;", u"var a=self.XPathResult;var a;",
        u"let a;/*const a=self.XPathResult;*/", u"let a;//const a=window.XPathResult;\n",
        u"let a;void 'const a=window.XPathResult;';", u"const a=window.XPathResult;{let a;",
        u"let a;{let a=window.XPathResult;}", u"let a=window.XPathResult;void a;",
        u"const a=window['XPathResult\\x00'];", u"const a=window.prototype;",
        u"let a;const b=window.XPathResult;", u"let a;obj.a=window.XPathResult;",
    }) {
        const auto item = follow(std::u16string(bad) + gap + u"a.#prototype");
        assert(!item.id && !item.slot);
    }

    auto never = [](int, int, std::uint16_t *) { assert(false); };
    for (int pos : {INT_MIN, -1, 10, INT_MAX})
        assert(!orbita::ApiMisses::follow(10, pos, {}, never).id);
    int total = 0;
    orbita::ApiMisses::follow(INT_MAX, INT_MAX - 1, alias,
        [&](int offset, int count, std::uint16_t *out) {
            assert(offset == INT_MAX - 4097 + total && count > 0 && count <= 256);
            total += count;
            std::fill_n(out, count, 0);
        });
    assert(total == 4097);
}

static void test_declaration_lists() {
    // A long gap excludes the independent 256-unit proximity scan.
    const auto gap = std::u16string(500, u' ');
    unsigned id = 0;
    for (View name : orbita::api_names) {
        const std::u16string n(name.begin(), name.end());
        const auto result = follow(u"var seed=0,w=window,C=w." + n + u";" +
                                   gap + u"C.#prototype");
        ++id;
        assert(result.id == (id <= 320 ? id : 0));
    }
    for (Source accepted : {
        u"var unused,C=window.XPathResult;", u"let x=0, C=globalThis.XPathResult;",
        u"const a=f(1,g('x,y'),[0,1]), w=self, C=w['XPathResult'];",
        u"var a=1, k='XPathResult', C=window[k];",
        u"var a=1, k='XPathResult', A=window[k], C=A;",
        u"let a=1, b=2, C=self.XPathResult;var another=0;",
        u"const a=';var x=1,', C=self.XPathResult;",
        u"function f(){var x=0,y=2,C=window.XPathResult;",
    }) assert(follow(std::u16string(accepted) + gap + u"C.#prototype").id == 320);
    auto alias = follow(u"function fn(w){var t=42,C=w.XPathResult;" + gap + u"C.#prototype");
    assert(alias.slot == 1 && alias.host_slot == 1 && alias.member == 320);
    assert(follow(u"#fn(globalThis)", alias).id == 320);
    assert(!follow(u"#fn({})", alias).id);
    const auto caller = follow(u"function fn(C){C.#prototype");
    assert(follow(u"let x=0,v=window.XPathResult;" + gap + u"#fn(v)", caller).id == 320);
    for (Source rejected : {
        u"let C; var a=0; a=1,C=self.XPathResult;",
        u"let C; var a=0\na=1,C=self.XPathResult;",
        u"let C; var a=0\u2028a=1,C=window.XPathResult;",
        u"let C; var a=0\u2029a=1,C=window.XPathResult;",
        u"let C; var z=f(1,C=window.XPathResult);",
        u"let C; var z=[1,C=window.XPathResult];",
        u"let C; var z=(1,C=window.XPathResult);",
        u"let C; var z=f([0),C=window.XPathResult;",
        u"let C; x(';var z=1,',C=window.XPathResult);",
        u"let C; x(/*;var v=1,*/1,C=window.XPathResult);",
        u"let C; var x=0; /*var z=0,*/z=0,C=window.XPathResult;",
        u"let t=1, C=window.XPathResult; C=undefined;",
        u"var x=0,w={}, C=w.XPathResult;",
        u"var t=1,w=window;w={};var x=0,C=w.XPathResult;",
        u"var x=1, C=window['XPathResult'+privateValue];",
        u"var x=1, C=window.privateName;",
        u"var x=1, C=window.prototype;",
        u"var x=1, C=window.XPathResult;void C;",
        u"let C;f(1, C=window.XPathResult);",
    }) {
        auto bad = follow(std::u16string(rejected) + gap + u"C.#prototype");
        assert(!bad.id && !bad.slot);
    }
    const auto deep = u"var t=" + std::u16string(33, u'(') + u"1" + std::u16string(33, u')');
    assert(!follow(deep + u",C=window.XPathResult;C.#prototype").id);
}

static void test_binding_context() {
    const auto gap = std::u16string(500, u' ');
    for (Source before : {
        u"const t=8/2;", u"var x=8,y=x/2;", u"const t=/[a-z/]+/i;",
        u"var f=function(){return /[}]/}, x=f();", u"const t=/a\\/b/gi;",
        u"const t=/no;var C=window.AudioContext;/;", u"const t=\x60plain text\x60;",
        u"const t=\x60\\\x60;let C=window.AudioContext;\x60;",
    }) assert(follow(std::u16string(before) + u"const C=window.XPathResult;" +
                     gap + u"C.#prototype").id == 320);
    const auto bound = u"let C=window.XPathResult;" + gap;
    for (Source guard : {u"if (flag) {", u"if(true){if(ready){", u"if(!flag){", u"if(1){if(!0){", u"if(false){}else{"})
        assert(follow(bound + std::u16string(guard) + u"C.#prototype").id == 320);
    const auto parameter = follow(u"function f(C){if(true){C.#prototype");
    assert(parameter.slot == 1 && !parameter.id);
    assert(follow(u"const t=/x/;const z=self.XPathResult;" + gap + u"#f(z)", parameter).id == 320);
    for (Source bad : {
        u"if (flag){let C;", u"if (C) {", u"if(flag){C=void 0;", u"catch(C){",
        u"while(C){", u"for(let C of values){", u"function f(C){", u"const t=(C)=>{",
        u"const t=4/(C=0);", u"const of=4;of/(C=0)/2;", u"obj.return/(C=0)/2;", u"const t=\x60\x24{C=undefined}\x60;", u"const t=8/2;C=0;",
    }) assert(!follow(bound + std::u16string(bad) + u"C.#prototype").id);
    for (Source bad : {
        u"let C;const p=/;const C=window.XPathResult;/;",
        u"let C;const p=\x60;const C=window.XPathResult;\x60;",
        u"let C;function q(){return /;var C=window.XPathResult;/}",
        u"let C;const p=/[x/;const C=window.XPathResult;/;",
        u"let C;const p=/[x]/v;const C=window.XPathResult;",
        u"let C;const p=\x60\x24{void 0} ;let C=window.XPathResult;\x60;",
        u"let C;const p=6/2;/*const C=window.XPathResult;*/",
        u"let C;const p=6/2; // const C=window.XPathResult;\n",
    }) assert(!follow(std::u16string(bad) + gap + u"C.#prototype").id);
}

using Site = orbita::ApiMisses::Site;
static Site site_at(std::u16string text) {
    const auto mark = text.find(u'#');
    assert(mark != Source::npos);
    text.erase(mark, 1);
    size_t end = mark > 4096 ? mark - 4096 : 0;
    Site site;
    const auto alias = orbita::ApiMisses::follow(int(text.size()), int(mark), {},
        [&](int start, int n, std::uint16_t *out) {
            assert(start >= 0 && size_t(start) == end && n > 0 && n <= 256);
            end += n;
            assert(end <= text.size() && end <= mark + 192);
            std::copy_n(text.data() + start, n, out);
        }, &site);
    assert(alias.id <= 320 && !(alias.id && alias.slot));
    assert(site.access <= 13 && site.binding <= 8 && site.stop <= 9 && site.member <= 683);
    return site;
}

static void test_computed_html_keys() {
    auto html = [](std::u16string source, Site &site, Alias input = {}) {
        const auto mark = source.find(u'#');
        assert(mark != Source::npos);
        source.erase(mark, 1);
        return orbita::ApiMisses::follow(int(source.size()), int(mark), input,
            [&](int offset, int count, std::uint16_t *out) {
                assert(offset >= 0 && count > 0 && count <= 256);
                assert(size_t(offset + count) <= source.size());
                std::copy_n(source.data() + offset, count, out);
            }, &site);
    };
    for (View name : orbita::api_names) {
        const auto middle = name.starts_with("HTML") && name.ends_with("Element") && name.size() > 11
            ? name.substr(4, name.size() - 11) : name;
        const std::u16string token(middle.begin(), middle.end());
        Site site;
        const auto key = html(u"const k='" + token + u"';const x=window['HTML' + k + \"Element\"];"
                              u"Object.create(x.#prototype)", site);
        assert(site.access == Site::Create && site.binding == Site::GlobalIndex);
        const auto expected = orbita::api_id("HTML" + std::string(middle) + "Element");
        assert(key.id == expected);
    }
    Site site;
    const auto input = html(u"function f(k){const x=self['HTML'+k+'Element'];x.#prototype}", site);
    assert(input.html && input.slot == 1 && input.key && !input.id);
    assert(html(u"#f('Frame')", site, input).id == orbita::api_id("HTMLFrameElement"));
    assert(!html(u"#f('XPathResult')", site, input).id);
    for (const auto *source : {
            u"const k='Frame';k='FrameSet';const x=window['HTML'+k+'Element'];x.#prototype",
            u"const k='Frame';const x=window['HTML'+other.k+'Element'];x.#prototype",
            u"const k='Frame';const x=window['HTML'+k()+'Element'];x.#prototype",
            u"const x=window['HTML'+'Fra'+'me'+'Element'];x.#prototype",
            u"const x=window['HTML'+'\\x46rame'+'Element'];x.#prototype",
            u"const x=local['HTML'+'Frame'+'Element'];x.#prototype",
            u"const x=self['HTML'+'Frame'+'ElementExtra'];x.#prototype",
            u"const x=window['html'+'Frame'+'Element'];x.#prototype",
            u"const x=window['HTML'+'private'+'Element'];x.#prototype"}) {
        Site other;
        const auto key = html(source, other);
        assert(!key.id && !key.slot);
    }
    // Leave the older misses-only protocol byte-for-byte unchanged.
    assert(!follow(u"const k='Frame';const x=window['HTML'+k+'Element'];x.#prototype").id);
}

static void test_exact_global_read() {
    auto matches = [](std::u16string src, int delta = 0) {
        const auto pos = src.find('@');
        assert(pos != Source::npos);
        src.erase(pos, 1);
        const auto mark = src.find('#');
        assert(mark != Source::npos);
        src.erase(mark, 1);
        Site site;
        orbita::ApiMisses::Keys keys;
        orbita::ApiMisses::follow(int(src.size()), int(mark), {},
            [&](int offset, int size, std::uint16_t *out) {
                assert(offset >= 0 && size >= 0 && size <= 256 && size_t(offset + size) <= src.size());
                std::copy_n(src.data() + offset, size, out);
            }, &site, &keys, int(pos) + delta);
        return keys.exact;
    };
    const std::u16string input = u"const x=window@[f(1,2)];Object.create(x.#prototype)";
    assert(matches(input));
    assert(matches(std::u16string(4200, u' ') + u"'🪐';" + input));
    assert(matches(u"let x=self @[key['[']];Object.create(x.#prototype)"));
    assert(matches(u"var x=globalThis@[f([1,2])], y=Object.create(x.#prototype)"));
    assert(!matches(u"var x=globalThis@[f([1,2])], y=0;Object.create(x.#prototype)"));
    assert(matches(u"var x=window@[lookup()];C.prototype=Object.create(x.#prototype)"));
    assert(matches(u"let x=self@[lookup()]; return Object.create(x.#prototype)"));
    assert(matches(u"var x=self@[lookup()]; const y = Object . create (x.#prototype)"));
    for (int delta : {-1, 1, INT_MIN, INT_MAX - 64}) assert(!matches(input, delta));
    for (auto wrong : {
        u"const x=window@[f()];if(fail)Object.create(x.#prototype)",
        u"const x=window@[f()];other();Object.create(x.#prototype)",
        u"const x=window@[f()];const y=z(),a=Object.create(x.#prototype)",
        u"const x=window@[f()]||undefined;Object.create(x.#prototype)",
        u"const x=window@[f()][1];Object.create(x.#prototype)",
        u"const x=window[window@[f()]];Object.create(x.#prototype)",
        u"const x=window@[f()];x.#prototype",
        u"const x=other@[f()];Object.create(x.#prototype)",
        u"const x=window@[f()];x=void 0;Object.create(x.#prototype)",
        u"window@[f()];const x=window[g()];Object.create(x.#prototype)",
        u"const x=window@[f()];Object.create(x.#prototypeX)",
    }) assert(!matches(wrong));
}

static void test_indexed_interface_lists() {
    auto keys = [](std::u16string source, bool enabled = true) {
        const auto mark = source.find(u'#');
        assert(mark != Source::npos);
        source.erase(mark, 1);
        Site site;
        orbita::ApiMisses::Keys result;
        orbita::ApiMisses::follow(int(source.size()), int(mark), {},
            [&](int offset, int count, std::uint16_t *out) {
                assert(offset >= 0 && count > 0 && count <= 256);
                assert(size_t(offset + count) <= source.size());
                assert(size_t(offset) + 4096 >= mark && size_t(offset + count) <= mark + 192);
                std::copy_n(source.data() + offset, count, out);
            }, enabled ? &site : nullptr, &result);
        assert(result.count <= std::size(result.ids));
        return Ids(result.ids, result.ids + result.count);
    };
    unsigned code = 0;
    for (View name : orbita::api_names) {
        const std::u16string token(name.begin(), name.end());
        ++code;
        const auto sample = u"const names=['Node','" + token +
            u"'];const x=window[names[1]];Object.create(x.#prototype)";
        const auto expected = code <= 320 ? Ids{code} : Ids{};
        assert(keys(sample) == expected);
        assert(keys(sample, false).empty());
    }
    assert(keys(u"let n=['XPathResult','WebGLTexture'];for (var k=0; k<n.length; k++) {"
                u"var a=self[n[k]];Object.create(a.#prototype)}") == Ids({320,302}));
    assert(keys(u"function f(){const n=['XPathResult'], a=globalThis[n[0]];"
                u"Object.create(a.#prototype)}") == Ids{320});
    for (const auto *text : {
            u"const n=['XPathResult','UnknownFixture'];const a=window[n[0]];",
            u"const n=['XPathResult'];n[0]='other';const a=window[n[0]];",
            u"const n=['XPathResult'];call(n);const a=window[n[0]];",
            u"const n=['XPathResult'];const a=window[n[1]];",
            u"const n=['XPathResult'];const a=window[n[-1]];",
            u"const n=['XPathResult'];const a=window[n[00]];",
            u"const n=['XPathResult'];const a=window[n[probe()]];",
            u"const n=['XPathResult'];const a=window[k[0]];",
            u"const n=['XPathResult'];const a=other[n[0]];",
            u"const n=['XPathResult'];const a=window[n[0]+suffix];",
            u"const n=['XPathResult'];const a=window[n[0].name];",
            u"const n=['XPathResult'];const a=window[n[key]];",
            u"const n=['XPathResult'];for(let i=0;i<n.length;++j){let a=window[n[i]];",
            u"const n=['XPathResult'];for(let i=0;i<other.length;i++){let a=window[n[i]];",
            u"const n=['XPathResult'];for(let i=0;i<n.length;++i){let a=window[n[j]];",
            u"const n=['XPathResult'];for(let i=0;i<n.length;++i){touch();let a=window[n[i]];",
            u"const n=['XPathResult'];for(let i=0;i<n.length;i+=2){let a=window[n[i]];",
            u"// ;const n=['XPathResult'];\nconst a=window[n[0]];",
            u"const n=['XPathResult'];{const a=window[n[0]];",
            u"const n=['XPathResult',];const a=window[n[0]];",
            u"const n=['XPathResult'+'X'];const a=window[n[0]];",
            u"const n=['XPath\\x52esult'];const a=window[n[0]];",
            u"const n=['XPathResult'/* */];const a=window[n[0]];",
            u"const n=[...other,'XPathResult'];const a=window[n[1]];"}) {
        assert(keys(std::u16string(text) + u"Object.create(a.#prototype)").empty());
    }
    std::u16string names = u"const n=[";
    for (int i=0; i<16; ++i) names += u"'Node',";
    assert(keys(names + u"'XPathResult'];const x=window[n[16]];Object.create(x.#prototype)").empty());
    assert(keys(u"const n=['XPathResult'];const x=window[n[0]];x.#prototype").empty());
}

static void test_literal_callbacks() {
    auto keys = [](std::u16string source, Alias incoming = {0, 1, true}) {
        const auto mark = source.find(u'#');
        assert(mark != Source::npos);
        source.erase(mark, 1);
        Site site;
        site.binding = Site::GlobalIndex;
        orbita::ApiMisses::Keys result;
        orbita::ApiMisses::follow(int(source.size()), int(mark), incoming,
            [&](int offset, int count, std::uint16_t *out) {
                assert(offset >= 0 && count > 0 && count <= 256);
                assert(size_t(offset + count) <= source.size());
                std::copy_n(source.data() + offset, count, out);
            }, &site, &result);
        return result;
    };
    unsigned code = 0;
    for (View name : orbita::api_names) {
        ++code;
        const std::u16string token(name.begin(), name.end());
        const auto result = keys(u"['" + token + u"'].#forEach(k=>{");
        assert(result.count == unsigned(code <= 320));
        if (result.count) assert(result.ids[0] == code);
    }
    const auto found = keys(u"['Node','XPathResult'].map#(function (k) {");
    assert(found.count == 2 && found.ids[0] == 203 && found.ids[1] == 320);
    for (const auto *value : {u"names['XPathResult'].#map(k=>{", u"['XPathResult',secret].#map(k=>{",
                              u"['XPathResult'].#map(fn)", u"['XPathResult'].#forEach((a,b)=>{",
                              u"['XPathResult'].#map(k=>k)", u"['XPathResult'].#other(k=>{",
                              u"['XPathResult'+'X'].#map(k=>{", u"['XPathResult'].#map(...[k=>{"})
        assert(!keys(value).count);
    for (Alias alias : {Alias{0, 2, true}, Alias{0, 1, false}, Alias{0, 1, true, 2}})
        assert(!keys(u"['XPathResult'].#forEach(k=>{", alias).count);
}

static void test_site() {
    // Exhaust every possible member and require complete, exact spellings.
    unsigned code = 0;
    for (View name : orbita::api_names) {
        ++code;
        const std::u16string token(name.begin(), name.end());
        const auto dot = site_at(u"let a=host.f; a.#prototype." + token);
        assert(dot.access == Site::Member && dot.member == code && dot.binding == Site::Property);
        const auto key = site_at(u"a#['prototype']['" + token + u"']");
        assert(key.access == Site::Member && key.member == code);
        const auto descriptor = site_at(u"Object.getOwnPropertyDescriptor(a#.prototype,'" + token + u"')");
        assert(descriptor.access == Site::Descriptor && descriptor.member == code);
    }
    const auto copy = site_at(u"function f(a,b){c.prototype = b.#prototype;}");
    assert(copy.access == Site::Copy && copy.binding == Site::Parameter);
    assert(site_at(u"x.#prototype.parentNodeX").member == 0);
    assert(site_at(u"x.#prototype.parentNodeπ").member == 0);
    assert(site_at(u"u.#prototype[hidden]").access == Site::Index);
    assert(site_at(u"x.#prototype['parentNode' + hidden]").member == 0);
    assert(site_at(u"x.#prototype." + std::u16string(173, u' ') + u"parentNodeX").member == 0);
    assert(site_at(u"Object.getOwnPropertyDescriptor(x.#prototype, '\\x70arentNode')").member == 0);
    assert(site_at(u"fake.Object.getOwnPropertyDescriptor(x.#prototype, 'parentNode')").member == 0);
    assert(site_at(u"x.#prototypeSome.member").access == Site::None);
    assert(site_at(u"const a=window[key];a.#prototype").binding == Site::GlobalIndex);
    assert(site_at(u"let a=window.Node; a=0; a.#prototype").stop == Site::Reuse);
    assert(site_at(u"foo; 'unterminated; a.#prototype").stop == Site::Syntax);
    const auto clipped = site_at(std::u16string(9000, u' ') + u"'unterminated;a.#prototype.parentNode");
    assert(clipped.stop == Site::ClippedSyntax && clipped.member == 559);
}

static void test_wide_interface_names() {
    unsigned id = 0;
    for (std::string_view name : orbita::api_names) {
        ++id;
        std::vector<std::uint16_t> units(name.begin(), name.end());
        assert(orbita::ApiMisses::wide_interface(units.data(), units.size()) == (id <= 320 ? id : 0));
        units[0] += 256;
        assert(!orbita::ApiMisses::wide_interface(units.data(), units.size()));
    }
    assert(!orbita::ApiMisses::wide_interface(nullptr, 0));
    const std::uint16_t long_name[65]{};
    assert(!orbita::ApiMisses::wide_interface(long_name, 65));
}

int main() {
    test_wide_interface_names();
    test_site();
    test_literal_callbacks();
    test_indexed_interface_lists();
    test_exact_global_read();
    test_computed_html_keys();
    test_binding_context();
    test_declaration_lists();
    test_aliases();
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
