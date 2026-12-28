// OBV1:APIMISS0001. Look for standard interface names near the throw and
// its callers. A spelling in the same expression is not proof of data flow.
#pragma once
#include <algorithm>
#include <cstdint>
#include <iterator>
#include <string_view>
#ifdef ORBITA_V8_STATIC
#include "v8-values.h"
#endif

namespace orbita {
inline constexpr const char *api_names[] = {
#include "v8-api-names.inc"
};
static_assert(std::size(api_names) == 683);
static_assert(std::string_view(api_names[319]) == "XPathResult");
static_assert(std::string_view(api_names[572]) == "prototype");

inline unsigned api_id(std::string_view name) {
    const auto end = std::end(api_names);
    const auto found = std::lower_bound(std::begin(api_names), end, name);
    return found != end && *found == name ? unsigned(found - api_names) + 1 : 0;
}

class ApiMisses {
    using View = std::string_view;
    // APICLUES001 IDs 1..320 are the capitalized names. Do not match
    // arbitrary identifiers, prefixes or escaped spellings.
    static constexpr unsigned interfaces = 320;
    static bool space(char c) { return c == ' ' || (c >= '\t' && c <= '\r'); }
    static bool part(char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
               (c >= '0' && c <= '9') || c == '$' || c == '_';
    }
    static unsigned member(View s, size_t i, bool complete) {
        const bool bracket = s[i] == '[';
        if (!bracket && s[i] != '.') return 0;
        auto j = i;
        while (j && space(s[j - 1])) --j;
        if (!j || !(part(s[j - 1]) || s[j - 1] == ')' || s[j - 1] == ']')) return 0;
        ++i;
        while (i < s.size() && space(s[i])) ++i;
        char quote = 0;
        if (bracket) {
            if (i == s.size() || (s[i] != '"' && s[i] != '\'')) return 0;
            quote = s[i++];
        }
        if (i == s.size() || s[i] < 'A' || s[i] > 'Z') return 0;
        const auto start = i;
        while (i < s.size() && part(s[i])) ++i;
        const View token(s.data() + start, i - start);
        if (bracket) {
            if (i == s.size() || s[i++] != quote) return 0;
            while (i < s.size() && space(s[i])) ++i;
            if (i == s.size() || s[i] != ']') return 0;
        } else if (i == s.size() ? !complete :
                   !space(s[i]) && View("()[]{}+-*/%&|^!~=<>,;:?.").find(s[i]) == View::npos)
            return 0;
        const auto id = api_id(token);
        return id <= interfaces ? id : 0;
    }
public:
    // The top frame contributes only text before the exact failed property.
    // In a caller, prefer argument expressions to preceding assignments.
    // Never copy a full source line, even when minification removed newlines.
    template<typename Copy, typename Visit>
    static void scan(int length, int position, bool caller, Copy copy, Visit visit) {
        if (position < 0 || position >= length) return;
        constexpr int before = 256, after = 192;
        const int left = std::min(position, before);
        const int right = caller ? std::min(length - position, after) : 0;
        if (left + right == 0) return;
        std::uint16_t units[before + after];
        copy(position - left, left + right, units);
        char ascii[before + after];
        for (int i = 0; i < left + right; ++i)
            ascii[i] = units[i] < 128 ? char(units[i]) : '\x7f';
        // Start a separate lexical scan at the V8 caller position. A cut
        // through a string in the left window must not hide call arguments.
        std::uint16_t preceding[before];
        unsigned used = 0;
        auto inspect = [&](View s, bool arguments) {
            for (size_t i = 0; i < s.size(); ++i) {
                const auto c = s[i];
                if (c == '\'' || c == '"' || c == '`') {
                    while (++i < s.size() && s[i] != c)
                        if (s[i] == '\\') ++i;
                    continue;
                }
                if (c == '/') {
                    // Stop at ambiguous division/regexp syntax.
                    if (i + 1 == s.size()) break;
                    if (s[i + 1] == '/') {
                        while (++i < s.size() && s[i] != '\n' && s[i] != '\r') {}
                    } else if (s[i + 1] == '*') {
                        i = s.find("*/", i + 2);
                        if (i == View::npos) break;
                        ++i;
                    } else break;
                    continue;
                }
                if (arguments && (c == ';' || c == '}' || c == ')')) break;
                if (!arguments && (c == '{' || c == '}')) used = 0;
                if (const auto id = member(s, i, arguments && right == length - position)) {
                    if (arguments) visit(id);
                    else preceding[used++] = std::uint16_t(id);
                }
            }
        };
        if (right) inspect(View(ascii + left, right), true);
        inspect(View(ascii, left), false);
        while (used) visit(preceding[--used]);
    }

#ifdef ORBITA_V8_STATIC
private:
    bool enabled = false;
    bool absent[interfaces]{};
    std::uint16_t codes[4]{};
    unsigned count = 0;

    // No ordinary Get(), no implicit conversion, no accessor calls. Ignore
    // proxy or unusually deep prototype chains instead of testing them.
    static bool missing(v8::Isolate *vm, Context ctx, unsigned id) {
        Text key;
        if (!v8::String::NewFromUtf8(vm, api_names[id - 1]).ToLocal(&key)) return false;
        Value object = ctx->Global();
        for (int depth = 0; depth < 4; ++depth) {
            if (!object->IsObject() || object->IsProxy()) return false;
            auto target = object.As<v8::Object>();
            if (target->HasRealNamedProperty(ctx, key).FromMaybe(true)) return false;
            object = target->GetPrototype();
            if (object.IsEmpty()) return false;
            if (object->IsNull()) return true;
        }
        return false;
    }
public:
    void installed(v8::Isolate *vm, Context ctx) {
        v8::HandleScope local(vm);
        using NoScript = v8::Isolate::DisallowJavascriptExecutionScope;
        NoScript guard(vm, NoScript::THROW_ON_FAILURE);
        for (unsigned i = 0; i < interfaces; ++i)
            absent[i] = missing(vm, ctx, i + 1);
        enabled = true;
    }

    void observe(v8::Isolate *vm, Context ctx, const v8::TryCatch &caught) {
        if (!enabled) return;
        v8::HandleScope local(vm);
        using NoScript = v8::Isolate::DisallowJavascriptExecutionScope;
        NoScript guard(vm, NoScript::THROW_ON_FAILURE);
        auto message = caught.Message();
        Text source;
        if (message.IsEmpty() || !message->GetSource(ctx).ToLocal(&source)) return;
        auto window = [&](Text text, int pos, bool caller) {
            if (text.IsEmpty()) return;
            scan(text->Length(), pos, caller, [&](int offset, int size, std::uint16_t *out) {
                text->Write(vm, offset, size, out);
            }, [&](unsigned id) {
                if (count == std::size(codes) || !absent[id - 1]) return;
                absent[id - 1] = false; // visit each code at most once
                if (missing(vm, ctx, id)) codes[count++] = std::uint16_t(id);
            });
        };
        window(source, message->GetStartPosition(), false);
        const auto stack = message->GetStackTrace();
        if (stack.IsEmpty()) return;
        for (int i = 1; i < std::min(3, stack->GetFrameCount()); ++i) {
            const auto frame = stack->GetFrame(vm, i);
            if (frame.IsEmpty() || !frame->IsUserJavaScript() || frame->IsEval()) break;
            window(frame->GetScriptSource(), frame->GetSourcePosition(), true);
        }
    }

    void finish(Bytes &response) const {
        if (response.size() + sizeof(codes) + 1 > kBody) return;
        for (auto code : codes) {
            response.push_back(Byte(code));
            response.push_back(Byte(code >> 8));
        }
        response.push_back(0xfb);
    }
#endif
};

#ifdef ORBITA_V8_STATIC
__attribute__((used,retain,aligned(16)))
static const char misses_protocol[] = "OBV1:APIMISS0001";
static_assert(sizeof(misses_protocol) - 1 == 16);
constexpr Byte kApiMisses = 0x02;
#endif
} // namespace orbita
