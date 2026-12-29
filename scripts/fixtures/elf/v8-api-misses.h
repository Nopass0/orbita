// OBV1:APIMISS0001. Look for standard interface names near the throw and
// its callers. A spelling in the same expression is not proof of data flow.
#pragma once
#include <algorithm>
#include <cstdint>
#include <iterator>
#include <string_view>
#include "v8-api-receiver.h"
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
    // The freestanding worker has no C++ exception runtime. Keep clipped
    // source windows empty on a missing offset, even on partial tokens.
    static View slice(View s, size_t pos, size_t count = View::npos) noexcept {
        if (pos >= s.size()) return {};
        return View(s.data() + pos, std::min(count, s.size() - pos));
    }
    static View trim(View s) {
        while (!s.empty() && space(s.front())) s.remove_prefix(1);
        while (!s.empty() && space(s.back())) s.remove_suffix(1);
        return s;
    }
    static bool identifier(View s) {
        return !s.empty() && !(s.front() >= '0' && s.front() <= '9') &&
               std::all_of(s.begin(), s.end(), part);
    }
    static bool mentioned(View s, View name) {
        for (size_t i = 0; i < s.size();) {
            if (!part(s[i])) { ++i; continue; }
            const auto start = i;
            while (i < s.size() && part(s[i])) ++i;
            if (slice(s, start, i - start) == name) return true;
        }
        return false;
    }
    static View pop_word(View &s) {
        s = trim(s);
        if (s.empty()) return {};
        auto end = s.size();
        while (!s.empty() && part(s.back())) s.remove_suffix(1);
        return View(s.data() + s.size(), end - s.size());
    }
    static unsigned literal(View s) {
        s = trim(s);
        if (s.size() < 3 || (s.front() != '"' && s.front() != '\'') ||
            s.front() != s.back()) return 0;
        const auto id = api_id(slice(s, 1, s.size() - 2));
        return id <= interfaces ? id : 0;
    }
    // A global subscript may be the first use of a simple parameter.
    // Keep only the one-based slot for the next frame, never a key or value.
    static unsigned parameter(View head, View key) {
        head = trim(head);
        const bool arrow = head.ends_with("=>");
        if (arrow) head = trim(slice(head, 0, head.size() - 2));
        if (arrow && !head.ends_with(')')) return pop_word(head) == key ? 1 : 0;
        const auto open = head.rfind('(');
        if (!head.ends_with(')') || open == View::npos) return 0;
        auto params = slice(head, open + 1, head.size() - open - 2);
        if (!arrow) {
            head = slice(head, 0, open);
            const auto word = pop_word(head);
            if (word != "function" && (!identifier(word) || pop_word(head) != "function")) return 0;
        }
        unsigned slot = 0;
        for (unsigned n = 1; ; ++n) {
            const auto comma = params.find(',');
            auto name = trim(slice(params, 0, comma));
            if (!identifier(name)) return 0;
            if (name == key) slot = n;
            if (comma == View::npos) return slot;
            params.remove_prefix(comma + 1);
        }
    }
    // Only a direct window[name], self[name] or globalThis[name]. Do not
    // infer a key from an arbitrary string in the same source window.
    static View subscript(View s, size_t open) {
        auto prefix = slice(s, 0, open);
        const auto base = pop_word(prefix);
        if (base != "window" && base != "self" && base != "globalThis") return {};
        if (!prefix.empty() && !space(prefix.back()) &&
            View("([{=,;:!?&|").find(prefix.back()) == View::npos) return {};
        if (trim(prefix).ends_with('.')) return {};
        const auto end = s.find(']', open + 1);
        if (end == View::npos) return {};
        const auto name = trim(slice(s, open + 1, end - open - 1));
        return identifier(name) ? name : View{};
    }
    // Match a literal declaration in this scope, invalidated on the first
    // intervening use of its binding. Ignore concatenation and escapes.
    struct Binding {
        View name;
        unsigned id = 0;
        size_t since = 0;
        void declaration(View s, size_t start, size_t end) {
            if (end >= s.size()) return;
            const auto value = literal(slice(s, start, end - start + 1));
            if (!value) return;
            const auto rest = trim(slice(s, end + 1));
            if (!rest.starts_with(';') && !rest.starts_with(',')) return;
            auto prefix = trim(slice(s, 0, start));
            if (!prefix.ends_with('=')) return;
            prefix.remove_suffix(1);
            const auto key = pop_word(prefix);
            const auto kind = pop_word(prefix);
            if (identifier(key) && (kind == "var" || kind == "let" || kind == "const"))
                *this = {key, value, end + 1};
        }
    };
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
    static unsigned scan(int length, int position, bool caller, Copy copy, Visit visit,
                         unsigned literal_slot = 0) {
        if (position < 0 || position >= length) return 0;
        constexpr int before = 256, after = 192;
        const int left = std::min(position, before);
        const int right = caller ? std::min(length - position, after) : 0;
        if (left + right == 0) return 0;
        std::uint16_t units[before + after];
        copy(position - left, left + right, units);
        char ascii[before + after];
        for (int i = 0; i < left + right; ++i)
            ascii[i] = units[i] < 128 ? char(units[i]) : '\x7f';
        // Start a separate lexical scan at the V8 caller position. A cut
        // through a string in the left window must not hide call arguments.
        std::uint16_t preceding[before];
        unsigned used = 0;
        unsigned next_slot = 0;
        // Retain the declaration only inside this frame. The key may be
        // used in a call argument, e.g. const k="Window"; use(self[k]).
        Binding local;
        View head, frame(ascii, left + right);
        size_t scope = 0;
        auto inspect = [&](View s, bool arguments) {
            size_t start = 0, depth = 0;
            unsigned slot = 1;
            char closers[after];
            for (size_t i = 0; i < s.size(); ++i) {
                const auto c = s[i];
                if (c == '\'' || c == '"' || c == '`') {
                    const auto begin = i;
                    while (++i < s.size() && s[i] != c)
                        if (s[i] == '\\') ++i;
                    if (!arguments) local.declaration(s, begin, i);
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
                if (arguments) {
                    // A nested call, array or object may precede the key.
                    // Stop at the outer call, even when another follows.
                    if (c == ';') break;
                    if (c == '(' || c == '[' || c == '{') {
                        if (!depth && c == '(') start = i + 1;
                        closers[depth++] = c == '(' ? ')' : c == '[' ? ']' : '}';
                    } else {
                        if (depth == 1 && closers[0] == ')' && (c == ',' || c == ')')) {
                            if (slot++ == literal_slot) {
                                if (auto id = literal(slice(s, start, i - start))) visit(id);
                            }
                            start = i + 1;
                        }
                        if (c == ')' || c == ']' || c == '}') {
                            if (!depth || closers[--depth] != c || (!depth && c == ')')) break;
                        }
                    }
                } else if (c == '{' || c == '}') {
                    used = next_slot = 0;
                    local = {};
                    head = c == '{' ? slice(s, 0, i) : View{};
                    scope = i + 1;
                }
                auto id = member(s, i, arguments && right == length - position);
                if (!id && c == '[' && (!arguments || (depth && closers[0] == ')'))) {
                    const auto key = subscript(s, i);
                    const auto at = i + (arguments ? left : 0);
                    if (key.empty()) continue;
                    if (key == local.name && !mentioned(slice(frame, local.since, at - local.since), key))
                        id = local.id;
                    else if (!head.empty() && !mentioned(slice(frame, scope, at - scope), key))
                        next_slot = parameter(head, key);
                }
                if (id && arguments) visit(id);
                else if (id) preceding[used++] = std::uint16_t(id);
            }
        };
        inspect(View(ascii, left), false);
        if (right) inspect(View(ascii + left, right), true);
        while (used) visit(preceding[--used]);
        return next_slot;
    }

private:
    // A minifier can place a simple alias far from the failed read. Follow
    // this binding without collecting other names in the source window.
    // Do not parse ambiguous regular expressions, template substitutions or
    // property assignments as declarations. Return npos for a broken span.
    // A minified line can contain divisions and regular expressions before
    // the actual binding. Treat a complete regexp as one opaque token and
    // leave division's right operand visible (it may reassign the binding).
    // Unsupported contexts, Unicode sets and incomplete spans stop the scan.
    static size_t slash_end(View s, size_t i) {
        if (i + 1 >= s.size()) return View::npos;
        if (s[i + 1] == '*') {
            const auto end = s.find("*/", i + 2);
            return end == View::npos ? end : end + 1;
        }
        if (s[i + 1] == '/') return s.find_first_of("\r\n", i + 2);

        auto prefix = trim(slice(s, 0, i));
        if (prefix.empty()) return View::npos;
        if (part(prefix.back())) {
            const auto word = pop_word(prefix);
            // A keyword can be used as the property in obj.return / n.
            if (trim(prefix).ends_with('.')) return i;
            // A contextual keyword may also be an ordinary binding.
            if (word == "yield" || word == "await" || word == "of" ||
                word == "break" || word == "continue" || word == "debugger") return View::npos;
            if (word != "return" && word != "throw" && word != "case" && word != "typeof" &&
                word != "void" && word != "delete" && word != "in" && word != "instanceof" &&
                word != "new" && word != "else" && word != "do" && word != "default" &&
                word != "extends") return i;
        } else if (View("([{:;,=!?&|").find(prefix.back()) == View::npos) return View::npos;
        bool group = false;
        while (++i < s.size()) {
            const auto c = s[i];
            if (c == '\r' || c == '\n' || c == '\x7f') return View::npos;
            if (c == '\\') { ++i; continue; }
            if (c == '[') {
                if (group) return View::npos;
                group = true;
            } else if (c == ']') group = false;
            else if (c == '/' && !group) {
                while (i + 1 < s.size() && part(s[i + 1]))
                    if (View("dgimsuy").find(s[++i]) == View::npos) return View::npos;
                return i;
            }
        }
        return View::npos;
    }

    // Only transparent conditional blocks may inherit a simple declaration
    // or parameter. Never cross a function, for binding or catch parameter.
    static bool conditional(View head) {
        head = trim(head);
        if (!head.ends_with(')')) return pop_word(head) == "else";
        const auto open = head.rfind('(');
        if (open == View::npos) return false;
        auto test = trim(slice(head, open + 1, head.size() - open - 2));
        if (test.starts_with('!')) test = trim(slice(test, 1));
        if (!identifier(test) && test != "0" && test != "1") return false;
        head = slice(head, 0, open);
        return pop_word(head) == "if" && !trim(head).ends_with('.');
    }

    static size_t lexical_end(View s, size_t i) {
        const auto c = s[i];
        if (c == '/') return slash_end(s, i);
        if (c == '`') {
            while (++i < s.size()) {
                if (s[i] == '\\') ++i;
                else if (s[i] == '`') return i;
                else if (s[i] == '$' && slice(s, i, 2) == "${") return View::npos;
            }
            return View::npos;
        }
        if (c == '\'' || c == '"') {
            while (++i < s.size()) {
                if (s[i] == '\\') ++i;
                else if (s[i] == c) return i;
                else if (s[i] == '\r' || s[i] == '\n') break;
            }
            return View::npos;
        }
        return i;
    }

    // An exact argument, not any occurrence in the enclosing call. Skip
    // nested calls, arrays, objects and strings in the other slots.
    static View argument(View s, unsigned slot) {
        const auto open = s.find('(');
        if (open == View::npos || !slot) return {};
        const auto callee = trim(slice(s, 0, open));
        if (callee.ends_with(".apply") || callee.ends_with(".call") ||
            callee.find_first_not_of("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_$.") != View::npos)
            return {};
        char closers[32]{')'};
        size_t depth = 1, start = open + 1;
        for (size_t i = start; i < s.size(); ++i) {
            const auto end = lexical_end(s, i);
            if (end == View::npos) return {};
            if (end != i) { i = end; continue; }
            const char c = s[i];
            // A spread argument invalidates all subsequent slot numbers.
            if (depth == 1 && c == '.' && slice(s, i, 3) == "...") return {};
            if (depth == 1 && (c == ',' || c == ')')) {
                if (--slot == 0) return trim(slice(s, start, i - start));
                start = i + 1;
            }
            if (c == '(' || c == '[' || c == '{') {
                if (depth == std::size(closers)) return {};
                closers[depth++] = c == '(' ? ')' : c == '[' ? ']' : '}';
            } else if (c == ')' || c == ']' || c == '}') {
                if (closers[--depth] != c || !depth) return {};
            } else if (c == ';') return {};
        }
        return {};
    }

public:
    // Only fixed interface IDs, argument indices and key flags can
    // cross a frame. Never retain a string or a reference to page data.
    struct Alias {
        unsigned id = 0, slot = 0;
        bool key = false;
        // A local object parameter is not necessarily the global object.
        // Require an exact Window argument in the calling frame.
        unsigned host_slot = 0, member = 0;
        bool html = false;
    };

private:
    static bool global_name(View name) {
        return name == "window" || name == "self" || name == "globalThis";
    }
    // A wrapper can receive both the lookup object and a key. Accept only
    // the first statement of a simple parameter list; a prior write, use
    // or nested block makes that relation uncertain.
    static Alias parameters(View before, View base, View name) {
        if (!identifier(base) || !identifier(name) || base == name) return {};
        before = trim(before);
        if (!before.ends_with('{')) return {};
        before.remove_suffix(1);
        const auto host = parameter(before, base), key = parameter(before, name);
        if (!host || !key || host == key) return {};
        return {0, key, true, host};
    }
    // A minifier may merge consecutive declarations. Accept a comma only
    // after complete declarators in the same statement. In particular, a
    // comma inside a call, array or expression must not establish a binding.
    static bool declaration_list(View s) {
        // Non-ASCII code units use 0x7f in the bounded view. They can
        // include JS line separators and hide an implicit semicolon.
        if (s.find_first_of("\r\n\x7f") != View::npos) return false;
        s = trim(s);
        if (!s.ends_with(',')) return false;
        const auto word = s.find_first_of(" \t\v\f");
        const auto kind = slice(s, 0, word);
        if (word == View::npos || (kind != "var" && kind != "let" && kind != "const"))
            return false;
        char closers[32];
        size_t depth = 0, start = word + 1;
        for (size_t i = start; i < s.size(); ++i) {
            const auto end = lexical_end(s, i);
            if (end == View::npos) return false;
            if (end != i) { i = end; continue; }
            const auto c = s[i];
            if (c == '(' || c == '[') {
                if (depth == std::size(closers)) return false;
                closers[depth++] = c == '(' ? ')' : ']';
            } else if (c == ')' || c == ']') {
                if (!depth || closers[--depth] != c) return false;
            } else if (!depth && c == ',') {
                const auto binding = trim(slice(s, start, i - start));
                const auto eq = binding.find('=');
                if (!identifier(trim(slice(binding, 0, eq)))) return false;
                if (eq == View::npos ? kind == "const" : trim(slice(binding, eq + 1)).empty())
                    return false;
                start = i + 1;
            }
        }
        return !depth && start == s.size();
    }
public:
    // PROTOSITE01 only classifies syntax. No position, page spelling or
    // value survives this scan. Code order is part of the wire protocol.
    struct Site {
        enum Access : std::uint8_t {
            None, Value, Member, Index, Assign, Copy, Create, Descriptor,
            Define, Inspect, Argument, Iterate, Return, Compare
        };
        enum Binding : std::uint8_t {
            Unknown, Parameter, Identifier, Property, GlobalProperty,
            Indexed, GlobalIndex, Call, Other
        };
        enum Stop : std::uint8_t {
            Unresolved, Syntax, Scope, Reuse, Expression, Caller, ArgumentSlot,
            Filtered, Limit, ClippedSyntax,
            // PROTOREAD01 only. The last miss might be unrelated to the
            // exception. Do not turn a failed correlation into a name.
            ReadInactive, ReadNone, ReadNameBudget, ReadTraceBudget, ReadUnlisted,
            ReadStack, ReadContext, ReadShape, ReadFiltered,
            // PROTOFILT01 distinguishes a real property from a failed
            // absence check. These results never publish a property ID.
            ReadInstalled, ReadAtThrow, ReadProxy, ReadDepth, ReadFailure
        };
        Access access = None;
        Binding binding = Unknown;
        Stop stop = Unresolved;
        std::uint16_t member = 0;
    };
    // A V8 string containing a standard ASCII key can still be backed by
    // UTF-16 storage. Compare code units in place, without conversions.
    static unsigned wide_interface(const std::uint16_t *key, size_t length) {
        if (!key || !length || length > 64) return 0;
        const auto end = api_names + interfaces;
        const auto at = std::lower_bound(api_names, end, key,
            [length](View name, const std::uint16_t *value) {
                return std::lexicographical_compare(name.begin(), name.end(), value, value + length);
            });
        if (at == end) return 0;
        const View name(*at);
        return name.size() == length && std::equal(name.begin(), name.end(), key)
            ? unsigned(at - api_names) + 1 : 0;
    }

    // IDs only. Candidates are still checked against the baseline and
    // current global object before any of the four output slots is used.
    struct Keys {
        std::uint16_t ids[16]{};
        unsigned count = 0;
        bool exact = false;
    };
private:
    // Accept only the exact form "HTML" + key + "Element". Compare the
    // middle of an existing dictionary entry instead of constructing a
    // name from page text. Never consult a JS value, object or getter.
    static unsigned html_literal(View text) {
        text = trim(text);
        if (text.size() < 3 || text.size() > 65 || text.front() != text.back() ||
            (text.front() != '"' && text.front() != '\'')) return 0;
        const auto middle = slice(text, 1, text.size() - 2);
        if (!identifier(middle)) return 0;
        for (unsigned i = 0; i < interfaces; ++i) {
            const View entry(api_names[i]);
            if (entry.size() == middle.size() + 11 && entry.starts_with("HTML") &&
                entry.ends_with("Element") && slice(entry, 4, middle.size()) == middle) return i + 1;
        }
        return 0;
    }
    static bool html_key(View &text) {
        if (text.size() < 18 || !(text.starts_with("'HTML'") || text.starts_with("\"HTML\"")) ||
            !(text.ends_with("'Element'") || text.ends_with("\"Element\""))) return false;
        const auto center = trim(slice(text, 6, text.size() - 15));
        if (center.size() < 3 || center.front() != '+' || center.back() != '+') return false;
        const auto key = trim(slice(center, 1, center.size() - 2));
        if (!identifier(key) && !html_literal(key)) return false;
        text = key;
        return true;
    }

    // Exact, adjacent declaration and use only. For an indexed loop the
    // current iteration is unknowable, so retain the whole bounded set of
    // dictionary IDs. Do not evaluate the index, read an array or call JS.
    static bool indexed_keys(View before, View value, bool clipped, Keys &out) {
        const auto left = value.find('[');
        if (left == View::npos || !value.ends_with(']')) return false;
        const auto list = trim(slice(value, 0, left));
        const auto key = trim(slice(value, left + 1, value.size() - left - 2));
        if (!identifier(list) || list.size() > 63 || key.empty() || key.size() > 63 ||
            list == key || global_name(list)) return false;
        auto prefix = trim(before);
        const bool loop = identifier(key);
        unsigned slot = 0;
        if (loop) {
            if (!prefix.ends_with('{')) return false;
            prefix.remove_suffix(1);
            prefix = trim(prefix);
            const auto open = prefix.rfind('(');
            if (open == View::npos || !prefix.ends_with(')')) return false;
            auto header = slice(prefix, open + 1, prefix.size() - open - 2);
            prefix = slice(prefix, 0, open);
            if (pop_word(prefix) != "for") return false;
            prefix = trim(prefix);
            if (!prefix.ends_with(';')) return false;
            auto take = [&](View token) {
                header = trim(header);
                if (!header.starts_with(token)) return false;
                header.remove_prefix(token.size());
                return true;
            };
            if ((!take("var") && !take("let")) || header.empty() || !space(header.front()) ||
                !take(key) || !take("=") || !take("0") || !take(";") ||
                !take(key) || !take("<") || !take(list) || !take(".") ||
                !take("length") || !take(";")) return false;
            if (take("++")) {
                if (!take(key)) return false;
            } else if (!take(key) || !take("++")) return false;
            if (!trim(header).empty()) return false;
        } else {
            if (key.size() > 2 || (key.size() > 1 && key.starts_with('0')) ||
                (!prefix.ends_with(';') && !prefix.ends_with(','))) return false;
            for (char c : key) {
                if (c < '0' || c > '9') return false;
                slot = slot * 10 + unsigned(c - '0');
            }
        }
        prefix.remove_suffix(1);
        prefix = trim(prefix);
        const auto open = prefix.rfind('[');
        if (open == View::npos || !prefix.ends_with(']')) return false;
        auto items = slice(prefix, open + 1, prefix.size() - open - 2);
        prefix = trim(slice(prefix, 0, open));
        if (!prefix.ends_with('=')) return false;
        prefix.remove_suffix(1);
        if (pop_word(prefix) != list) return false;
        const auto kind = pop_word(prefix);
        if (kind != "const" && kind != "var" && kind != "let") return false;
        const auto at = prefix.size();
        prefix = trim(prefix);
        if (prefix.empty() ? clipped : !prefix.ends_with(';') && !prefix.ends_with('{'))
            return false;
        // Never infer an initializer from a comment or clipped literal.
        if (slice(before, at).find_first_of("\r\n\x7f") != View::npos) return false;
        for (size_t i = 0; i < at; ++i) {
            const auto end = lexical_end(before, i);
            if (end >= at) return false;
            i = end;
        }
        Keys keys;
        while (true) {
            if (keys.count == std::size(keys.ids)) return false;
            const auto comma = items.find(',');
            const auto id = literal(slice(items, 0, comma));
            if (!id) return false;
            keys.ids[keys.count++] = std::uint16_t(id);
            if (comma == View::npos) break;
            items.remove_prefix(comma + 1);
        }
        if (!loop) {
            if (slot >= keys.count) return false;
            keys.ids[0] = keys.ids[slot];
            keys.count = 1;
        }
        out = keys;
        return true;
    }

    static bool inline_callback(View args) {
        args = trim(args);
        const bool function = args.starts_with("function");
        if (function) args = trim(slice(args, 8));
        const auto end = args.find(function ? ")" : "=>");
        if (end == View::npos) return false;
        auto first = trim(slice(args, 0, end));
        if (function) {
            if (!first.starts_with('(')) return false;
            first = trim(slice(first, 1));
        } else if (first.starts_with('(') && first.ends_with(')')) {
            first = trim(slice(first, 1, first.size() - 2));
        }
        return identifier(first) && trim(slice(args, end + (function ? 1 : 2))).starts_with('{');
    }

    // Array callbacks receive elements, not the function argument of the
    // forEach/map call. Only accept a direct array of known literal names,
    // followed by an inline, single-parameter callback. Do not read JS
    // values or invoke getters. An earlier, unrelated literal is no clue.
    static bool element_keys(View prefix, View call, bool clipped, Site &site, Keys &keys, bool html) {
        const auto open = call.find('(');
        if (open == View::npos) return false;
        auto method = trim(slice(call, 0, open));
        prefix = trim(prefix);
        if (method.empty()) method = pop_word(prefix);
        if (method.starts_with('.')) method.remove_prefix(1);
        else {
            if (!prefix.ends_with('.')) return false;
            prefix.remove_suffix(1);
        }
        if (method != "forEach" && method != "map") return false;
        auto reject = [&](Site::Stop reason) {
            site.stop = reason;
            keys.count = 0;
            return true;
        };
        if (!inline_callback(slice(call, open + 1))) return reject(Site::Expression);
        const auto array = trim(prefix);
        if (!array.ends_with(']')) return reject(Site::Scope);
        const auto begin = array.rfind('[');
        if (begin == View::npos) return reject(clipped ? Site::ClippedSyntax : Site::Syntax);
        const auto prior = trim(slice(array, 0, begin));
        if (prior.empty() && clipped) return reject(Site::ClippedSyntax);
        if (!prior.empty() && View(";{(=,:").find(prior.back()) == View::npos)
            return reject(Site::Expression);
        auto items = slice(array, begin + 1, array.size() - begin - 2);
        while (true) {
            if (keys.count == std::size(keys.ids)) return reject(Site::Limit);
            const auto comma = items.find(',');
            const auto item = slice(items, 0, comma);
            const auto id = html ? html_literal(item) : literal(item);
            if (!id) return reject(Site::Expression);
            keys.ids[keys.count++] = std::uint16_t(id);
            if (comma == View::npos) return true;
            items.remove_prefix(comma + 1);
        }
    }

    static unsigned quoted_member(View s, char close) {
        s = trim(s);
        if (!s.starts_with('"') && !s.starts_with('\'')) return 0;
        const auto end = s.find(s.front(), 1);
        if (end == View::npos) return 0;
        const auto rest = trim(slice(s, end + 1));
        if (!rest.starts_with(close)) return 0;
        return api_id(slice(s, 1, end - 1));
    }

    // The exact .prototype or ["prototype"] must match the V8 position.
    // The following token can yield an existing APICLUES001 code only.
    static void use_site(Site &site, View prefix, View suffix, bool complete) {
        if (!ApiReceiver::prototype(prefix, suffix, complete)) return;
        const auto token = pop_word(prefix);
        prefix = trim(prefix);
        if (!identifier(token) || prefix.ends_with('.')) return;
        suffix = trim(suffix);
        if (suffix.starts_with('.')) {
            site.access = Site::Member;
            auto rhs = trim(slice(suffix, 1));
            size_t i = 0;
            while (i < rhs.size() && part(rhs[i])) ++i;
            if (i == rhs.size() ? complete :
                space(rhs[i]) || View("()[]{}+-*/%&|^!~=<>,;:?.").find(rhs[i]) != View::npos)
                site.member = api_id(slice(rhs, 0, i));
            return;
        }
        if (suffix.starts_with('[')) {
            site.member = quoted_member(slice(suffix, 1), ']');
            site.access = site.member ? Site::Member : Site::Index;
            return;
        }
        if (suffix.starts_with("==") || suffix.starts_with("!=")) {
            site.access = Site::Compare;
            return;
        }
        if (suffix.starts_with('=')) { site.access = Site::Assign; return; }
        site.access = Site::Value;
        if (prefix.ends_with('=')) {
            prefix.remove_suffix(1);
            if (pop_word(prefix) == "prototype" && trim(prefix).ends_with('.'))
                site.access = Site::Copy;
        } else if (prefix.ends_with('(')) {
            prefix.remove_suffix(1);
            const auto method = pop_word(prefix);
            if (method.empty()) return;
            site.access = Site::Argument;
            prefix = trim(prefix);
            if (!prefix.ends_with('.')) return;
            prefix.remove_suffix(1);
            const auto owner = pop_word(prefix);
            if (trim(prefix).ends_with('.') || (owner != "Object" && owner != "Reflect")) return;
            if (method == "create" && owner == "Object") site.access = Site::Create;
            else if (method == "getOwnPropertyDescriptor" || method == "defineProperty") {
                site.access = method == "defineProperty" ? Site::Define : Site::Descriptor;
                if (suffix.starts_with(','))
                    site.member = quoted_member(slice(suffix, 1), site.access == Site::Define ? ',' : ')');
            } else if (method == "getOwnPropertyDescriptors" || method == "getPrototypeOf" ||
                       method == "getOwnPropertyNames" || method == "ownKeys" || method == "keys")
                site.access = Site::Inspect;
        } else if (prefix.ends_with(',')) site.access = Site::Argument;
        else {
            const auto word = pop_word(prefix);
            if (word == "in" || word == "of") site.access = Site::Iterate;
            else if (word == "return") site.access = Site::Return;
        }
    }

    static Site::Binding declaration(View value) {
        value = trim(value);
        size_t end = 0;
        while (end < value.size() && part(value[end])) ++end;
        const auto base = slice(value, 0, end);
        if (!identifier(base)) return Site::Other;
        const auto rest = trim(slice(value, end));
        if (rest.empty()) return Site::Identifier;
        if (rest.starts_with('(')) return Site::Call;
        if (rest.starts_with('.')) return global_name(base) ? Site::GlobalProperty : Site::Property;
        if (rest.starts_with('[')) return global_name(base) ? Site::GlobalIndex : Site::Indexed;
        return Site::Other;
    }

    // A previous execution of the same initializer may have taken a
    // different branch. Accept only an immediately following create call,
    // optionally returning or assigning its result.
    static bool direct_create(View s) {
        s = trim(s);
        if (!s.starts_with(',') && !s.starts_with(';')) return false;
        s = trim(slice(s, 1));
        if (!s.ends_with('(')) return false;
        s.remove_suffix(1);
        if (pop_word(s) != "create") return false;
        s = trim(s);
        if (!s.ends_with('.')) return false;
        s.remove_suffix(1);
        if (pop_word(s) != "Object") return false;
        s = trim(s);
        if (s.empty() || s == "return") return true;
        if (!s.ends_with('=')) return false;
        s.remove_suffix(1);
        const auto lhs = pop_word(s);
        if (!identifier(lhs)) return false;
        s = trim(s);
        if (lhs == "prototype" && s.ends_with('.')) {
            s.remove_suffix(1);
            return identifier(trim(s));
        }
        return s.empty() || s == "var" || s == "let" || s == "const";
    }

    // The V8 position must be the opening bracket of the whole initializer,
    // never an inner property, a neighbouring test or a fallback expression.
    static bool exact_read(View rhs, const char *position) {
        rhs = trim(rhs);
        const auto start = rhs.find('[');
        if (start == View::npos || position != rhs.data() + start ||
            !global_name(trim(slice(rhs, 0, start)))) return false;
        unsigned depth = 1;
        for (size_t i = start + 1; i < rhs.size(); ++i) {
            const auto end = lexical_end(rhs, i);
            if (end == View::npos) return false;
            if (end != i) { i = end; continue; }
            if (rhs[i] == '[') ++depth;
            if (rhs[i] == ']' && !--depth) {
                return direct_create(slice(rhs, i + 1));
            }
        }
        return false;
    }

    static Alias resolve(View before, View value, bool key, Site *site, bool clipped,
                         bool html, Keys *keys, const char *read = nullptr) {
        auto stop = [site](Site::Stop reason) -> Alias {
            if (site) site->stop = reason;
            return {};
        };
        unsigned member_id = 0;
        for (unsigned hop = 0; hop < 4; ++hop) {
            value = trim(value);
            if (member_id) {
                // A minified base like w.Interface counts only after we
                // have established the declaration or argument for w.
                if (global_name(value)) return {member_id};
            } else if (key) {
                if (!html) {
                    if (const auto id = literal(value)) return {id};
                }
            } else {
                size_t end = 0;
                while (end < value.size() && part(value[end])) ++end;
                const auto base = slice(value, 0, end);
                const bool global = global_name(base);
                const auto property = trim(slice(value, end));
                if (property.starts_with('.')) {
                    member_id = api_id(trim(slice(property, 1)));
                    if (!member_id || member_id > interfaces) return stop(Site::Expression);
                    if (global) return {member_id};
                    value = base;
                } else if (property.starts_with('[') && property.ends_with(']')) {
                    value = trim(slice(property, 1, property.size() - 2));
                    if (const auto id = literal(value)) {
                        if (global) return {id};
                        member_id = id;
                        value = base;
                    } else if (global) key = true;
                    else return parameters(before, base, value);
                }
            }
            if (key && site && site->binding == Site::GlobalIndex) {
                if (!html && keys && site->access == Site::Create &&
                    indexed_keys(before, value, clipped, *keys)) return {};
                if (!html) html = html_key(value);
                if (html) {
                    if (const auto id = html_literal(value)) return {id};
                }
            }
            if (!identifier(value) || value.size() > 63) return stop(Site::Expression);
            // Require the most recent use in this block to be the exact
            // declaration. A write or another mention invalidates the link.
            struct Scope { size_t open = 0, found = View::npos, group = 0; };
            Scope scopes[32];
            size_t statement = 0;
            unsigned depth = 0;
            for (size_t i = 0; i < before.size(); ++i) {
                const auto last = lexical_end(before, i);
                if (last == View::npos) return stop(clipped ? Site::ClippedSyntax : Site::Syntax);
                if (last != i) { i = last; continue; }
                if (before[i] == ';' || before[i] == '{' || before[i] == '}')
                    statement = i + 1;
                if (before[i] == '{') {
                    if (depth + 1 == std::size(scopes)) return stop(Site::Limit);
                    scopes[++depth] = {i};
                } else if (before[i] == '}') {
                    // Ignore an unrelated nested block. If it refers to
                    // this binding, do not presume its old value survives.
                    if (!depth) scopes[0] = {};
                    else if (scopes[depth--].found != View::npos)
                        scopes[depth].found = before.size();
                } else if (part(before[i])) {
                    const auto first = i;
                    while (i + 1 < before.size() && part(before[i + 1])) ++i;
                    if (slice(before, first, i - first + 1) == value) {
                        scopes[depth].found = first;
                        scopes[depth].group = statement;
                    }
                }
            }
            while (depth && scopes[depth].found == View::npos &&
                   conditional(slice(before, 0, scopes[depth].open))) --depth;
            const auto [open, found, group] = scopes[depth];
            if (found == before.size()) return stop(Site::Reuse);
            if (found == View::npos) {
                if (!depth) return stop(Site::Scope);
                const auto slot = parameter(slice(before, 0, open), value);
                if (!slot) return stop(Site::Scope);
                if (site && !site->binding) site->binding = Site::Parameter;
                if (member_id) return {0, slot, false, slot, member_id};
                return {0, slot, key, 0, 0, html};
            }
            auto prefix = trim(slice(before, 0, found));
            if (prefix.ends_with(',')) {
                // Retain the earlier declarations for a second alias hop.
                if (!declaration_list(slice(before, group, found - group))) return stop(Site::Reuse);
            } else {
                const auto kind = pop_word(prefix);
                if (kind != "const" && kind != "let" && kind != "var") return stop(Site::Reuse);
                if (!prefix.empty() && !space(prefix.back()) &&
                    View("({;").find(prefix.back()) == View::npos) return stop(Site::Expression);
            }
            auto rhs = trim(slice(before, found + value.size()));
            if (!rhs.starts_with('=')) return stop(Site::Expression);
            rhs.remove_prefix(1);
            const auto end = rhs.find_first_of(";,");
            if (end == View::npos) return stop(Site::Expression);
            before = prefix;
            value = slice(rhs, 0, end);
            if (site && !site->binding) {
                site->binding = declaration(value);
                if (read && keys && site->access == Site::Create && site->binding == Site::GlobalIndex)
                    keys->exact = exact_read(rhs, read);
            }
        }
        return stop(Site::Limit);
    }

public:
    // Called only when the narrow scan found no candidates. Offsets and
    // lengths stay in UTF-16 code units, even for non-ASCII documents.
    template<typename Copy>
    static Alias follow(int length, int position, Alias incoming, Copy copy, Site *site = nullptr,
                        Keys *keys = nullptr, int read = -1) {
        if (position < 0 || position >= length || incoming.id) return {};
        constexpr int before = 4096, after = 192;
        const int left = std::min(position, before);
        const int right = incoming.slot || site ? std::min(length - position, after) : 0;
        if (left + right == 0) return {};
        char ascii[before + after];
        for (int i = 0; i < left + right;) {
            std::uint16_t chunk[256];
            const auto n = std::min(left + right - i, 256);
            copy(position - left + i, n, chunk);
            for (int j = 0; j < n; ++j)
                ascii[i + j] = chunk[j] < 128 ? char(chunk[j]) : '\x7f';
            i += n;
        }
        View prefix(ascii, left);
        if (incoming.slot) {
            const View call(ascii + left, right);
            if (site && keys && site->binding == Site::GlobalIndex && incoming.key &&
                incoming.slot == 1 && !incoming.host_slot && !incoming.member &&
                element_keys(prefix, call, left != position, *site, *keys, incoming.html)) return {};
            if (incoming.host_slot) {
                if (!global_name(argument(call, incoming.host_slot))) {
                    if (site) site->stop = Site::ArgumentSlot;
                    return {};
                }
                if (incoming.member) return {incoming.member};
            }
            const auto value = argument(call, incoming.slot);
            if (value.empty()) {
                if (site) {
                    const auto open = call.find('(');
                    site->stop = Site::ArgumentSlot;
                    if (open != View::npos && trim(slice(call, open + 1)).starts_with("..."))
                        site->stop = Site::Expression;
                    else if (right < length - position && call.find(')') == View::npos)
                        site->stop = Site::ClippedSyntax;
                }
                return {};
            }
            return resolve(prefix, value, incoming.key, site, left != position, incoming.html, keys);
        }
        if (site) use_site(*site, prefix, View(ascii + left, right), right == length - position);
        // ApiReceiver has already checked the exact .prototype or subscript.
        prefix = trim(prefix);
        if (prefix.ends_with('.') || prefix.ends_with('[')) prefix.remove_suffix(1);
        const auto token = pop_word(prefix);
        const auto *point = (position - left <= read && read < position)
            ? ascii + (read - (position - left)) : nullptr;
        return resolve(prefix, token, false, site, left != position, false, keys, point);
    }

#ifdef ORBITA_V8_STATIC
    // For PROTOSITE01 only. Observe a bounded number of *missing* global
    // property reads while one classic script runs. Never install a property,
    // return a value or touch a page getter. The key stays inside V8.
    class Read {
        static constexpr unsigned slot = 2; // 0 channel, 1 module loader
        v8::Isolate *owner = nullptr;
        unsigned names = 2048, remaining = 64;
        // Keep the existing budget for recognized standard interfaces.
        // Only PROTOFILT01 spends up to 16 extra bounded stack samples
        // matching the location of an unlisted miss. Never retain its key.
        unsigned unlisted = 16;
        int script = -1, position = -1;
        // Match all frames that follow() can inspect. Earlier profiles
        // retain their original two-frame limit and matching rules.
        struct Caller { int script, position; };
        Caller callers[2]{};
        int depth = 0, limit = 2;
        std::uint16_t id = 0;
        bool running = false, correlate = false, positioned = false;
        Site::Stop reason = Site::ReadNone;

        static unsigned match(v8::Isolate *vm, v8::Local<v8::Name> name) {
            if (!name->IsString()) return 0;
            const auto key = name.As<v8::String>();
            if (!key->Length() || key->Length() > 64) return 0;
            // No allocation, JS, conversion or copy while borrowing V8 storage.
            const v8::String::ValueView contents(vm, key);
            if (!contents.is_one_byte()) return wide_interface(contents.data16(), contents.length());
            const auto code = api_id({reinterpret_cast<const char *>(contents.data8()),
                                      contents.length()});
            return code <= interfaces ? code : 0;
        }
        static v8::Intercepted observe(v8::Local<v8::Name> key,
                                       const v8::PropertyCallbackInfo<v8::Value> &info) {
            auto *vm = info.GetIsolate();
            auto *read = active(vm);
            if (!read || !read->running) return v8::Intercepted::kNo;
            read->id = 0; // unknown or over budget must invalidate any earlier hit
            read->positioned = false;
            read->reason = read->names ? Site::ReadTraceBudget : Site::ReadNameBudget;
            if (!read->names || !read->remaining) return v8::Intercepted::kNo;
            --read->names;
            read->reason = Site::ReadUnlisted;
            const auto id = match(vm, key);
            if (id) {
                --read->remaining;
            } else {
                if (!read->correlate) return v8::Intercepted::kNo;
                read->reason = Site::ReadTraceBudget;
                if (!read->unlisted) return v8::Intercepted::kNo;
                --read->unlisted;
            }
            read->reason = Site::ReadStack;
            v8::HandleScope scope(vm);
            using Trace = v8::StackTrace;
            const auto stack = Trace::CurrentStackTrace(vm, read->limit,
                Trace::StackTraceOptions(Trace::kScriptId | Trace::kColumnOffset));
            if (!stack.IsEmpty() && stack->GetFrameCount()) {
                const auto frame = stack->GetFrame(vm, 0);
                if (!frame.IsEmpty() && frame->IsUserJavaScript() && !frame->IsEval()) {
                    read->depth = std::min(stack->GetFrameCount(), read->limit);
                    for (int i = 1; i < read->depth; ++i) {
                        const auto caller = stack->GetFrame(vm, i);
                        if (caller.IsEmpty() || !caller->IsUserJavaScript() || caller->IsEval() ||
                            caller->GetScriptId() <= 0 || caller->GetSourcePosition() < 0)
                            return v8::Intercepted::kNo;
                        read->callers[i - 1] = {caller->GetScriptId(), caller->GetSourcePosition()};
                    }
                    read->script = frame->GetScriptId();
                    read->position = frame->GetSourcePosition();
                    read->id = std::uint16_t(id);
                    read->positioned = true;
                }
            }
            return v8::Intercepted::kNo;
        }
    public:
        static v8::Local<v8::ObjectTemplate> window(v8::Isolate *vm) {
            auto global = v8::ObjectTemplate::New(vm);
            using Flags = v8::PropertyHandlerFlags;
            global->SetHandler(v8::NamedPropertyHandlerConfiguration(observe, nullptr, nullptr,
                nullptr, nullptr, {}, Flags(unsigned(Flags::kNonMasking) |
                                            unsigned(Flags::kOnlyInterceptStrings))));
            return global;
        }
        static Read *active(v8::Isolate *vm) {
            return slot < vm->GetNumberOfDataSlots() ? static_cast<Read *>(vm->GetData(slot))
                                                     : nullptr;
        }
        void start(v8::Isolate *vm, bool filter) {
            if (slot >= vm->GetNumberOfDataSlots() || active(vm)) return;
            correlate = filter;
            limit = filter ? int(std::size(callers)) + 1 : 2;
            owner = vm;
            running = true;
            vm->SetData(slot, this);
        }
        void stop() { running = false; }
        ~Read() { if (owner) owner->SetData(slot, nullptr); }
        int offset(int origin, v8::Local<v8::StackTrace> stack) const {
            if (!positioned || origin <= 0 || script != origin || stack.IsEmpty() ||
                !stack->GetFrameCount()) return -1;
            // A wrapper can call the same helper twice with different keys.
            if (std::min(stack->GetFrameCount(), limit) != depth) return -1;
            for (int i = 1; i < depth; ++i) {
                const auto caller = stack->GetFrame(owner, i);
                const auto &expected = callers[i - 1];
                if (caller.IsEmpty() || !caller->IsUserJavaScript() || caller->IsEval() ||
                    expected.script != caller->GetScriptId() ||
                    expected.position != caller->GetSourcePosition()) return -1;
            }
            return position;
        }
        unsigned code() const { return id; }
        Site::Stop status(int at, bool exact) const {
            if (!positioned) return reason;
            if (at < 0) return Site::ReadContext;
            if (!exact) return Site::ReadShape;
            return id ? Site::ReadFiltered : Site::ReadUnlisted;
        }
    };

private:
    bool enabled = false, with_site = false, with_read = false, with_filter = false;
    Site site;
    // Unresolved means no exclusion. Keep the first refusal even when a
    // nearby spelling and the observed index both nominate the same code.
    Site::Stop excluded[interfaces]{};
    std::uint16_t codes[4]{};
    unsigned count = 0;

    // No Get(), conversion, accessor or proxy traps. A stock Window already
    // needs four visits. Allow four more ordinary prototypes on explicit
    // request, but still require a terminal null for every accepted miss.
    Site::Stop exclusion(v8::Isolate *vm, Context ctx, unsigned id, Site::Stop present) const {
        Text key;
        if (!v8::String::NewFromUtf8(vm, api_names[id - 1]).ToLocal(&key)) return Site::ReadFailure;
        Value object = ctx->Global();
        const int limit = with_filter ? 8 : 4;
        for (int depth = 0; depth < limit; ++depth) {
            if (!object->IsObject()) return Site::ReadFailure;
            if (object->IsProxy()) return Site::ReadProxy;
            auto target = object.As<v8::Object>();
            bool found;
            if (!target->HasRealNamedProperty(ctx, key).To(&found)) return Site::ReadFailure;
            if (found) return present;
            object = target->GetPrototype();
            if (object.IsEmpty()) return Site::ReadFailure;
            if (object->IsNull()) return Site::Unresolved;
        }
        return Site::ReadDepth;
    }
public:
    void enable_site(bool enabled, bool read, bool filter) {
        with_site = enabled;
        with_read = read;
        with_filter = filter;
    }
    void installed(v8::Isolate *vm, Context ctx) {
        v8::HandleScope local(vm);
        using NoScript = v8::Isolate::DisallowJavascriptExecutionScope;
        NoScript guard(vm, NoScript::THROW_ON_FAILURE);
        for (unsigned i = 0; i < interfaces; ++i)
            excluded[i] = exclusion(vm, ctx, i + 1, Site::ReadInstalled);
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
        auto candidate = [&](unsigned id) {
            if (!id || id > interfaces || count == std::size(codes)) return;
            auto &reason = excluded[id - 1];
            if (reason != Site::Unresolved) return;
            reason = exclusion(vm, ctx, id, Site::ReadAtThrow);
            if (reason == Site::Unresolved) {
                reason = Site::Filtered; // already reported, visit each code only once
                codes[count++] = std::uint16_t(id);
            }
        };
        Text frames[3] = {source};
        int positions[3] = {message->GetStartPosition()};
        int used = 1;
        const auto stack = message->GetStackTrace();
        if (!stack.IsEmpty()) {
            for (int i = 1; i < std::min(3, stack->GetFrameCount()); ++i) {
                const auto frame = stack->GetFrame(vm, i);
                if (frame.IsEmpty() || !frame->IsUserJavaScript() || frame->IsEval()) break;
                frames[used] = frame->GetScriptSource();
                if (frames[used].IsEmpty()) break;
                positions[used++] = frame->GetSourcePosition();
            }
        }
        auto copy = [vm](Text text) {
            return [vm, text](int offset, int size, std::uint16_t *out) {
                text->Write(vm, offset, size, out);
            };
        };
        unsigned slot = 0;
        for (int i = 0; i < used; ++i)
            slot = scan(frames[i]->Length(), positions[i], i != 0, copy(frames[i]), candidate, slot);
        if (count) return;
        Alias binding;
        Keys keys;
        const auto *read = with_site ? Read::active(vm) : nullptr;
        const auto offset = read ? read->offset(message->GetScriptOrigin().ScriptId(), stack) : -1;
        for (int i = 0; i < used; ++i) {
            binding = follow(frames[i]->Length(), positions[i], binding, copy(frames[i]),
                             with_site ? &site : nullptr, &keys, i == 0 ? offset : -1);
            // Only the faulting frame can establish exact_read. A key passed
            // as an argument can resolve to Expression in a caller instead.
            // Apply the same absence checks there before reporting a failed
            // check. Keep legacy trailers and all other refusal modes intact.
            if ((!i || with_filter) && keys.exact && !keys.count && !binding.slot &&
                !binding.id && site.stop == Site::Expression && read) candidate(read->code());
            if (!binding.slot) break;
        }
        candidate(binding.id);
        for (unsigned i = 0; i < keys.count; ++i) candidate(keys.ids[i]);
        if (binding.slot) site.stop = Site::Caller;
        if ((binding.id || keys.count) && !count) site.stop = Site::Filtered;
        if (with_read && !count && site.access == Site::Create &&
            site.binding == Site::GlobalIndex && site.stop == Site::Expression) {
            site.stop = read ? read->status(offset, keys.exact) : Site::ReadInactive;
            if (with_filter && read && site.stop == Site::ReadFiltered) {
                const auto id = read->code();
                const auto reason = id && id <= interfaces ? excluded[id - 1] : Site::ReadFailure;
                site.stop = reason >= Site::ReadInstalled ? reason : Site::ReadFailure;
            }
        }
    }

    void finish(Bytes &response) const {
        if (response.size() + sizeof(codes) + 1 > kBody) return;
        for (auto code : codes) {
            response.push_back(Byte(code));
            response.push_back(Byte(code >> 8));
        }
        response.push_back(0xfb);
        if (with_site && response.size() + 6 <= kBody) {
            // Preserve every existing field. Only an empty candidate list
            // for this exact failure may be accompanied by site hints.
            const Site out = count ? Site{} : site;
            response.push_back(out.access);
            response.push_back(out.binding);
            response.push_back(out.stop);
            response.push_back(Byte(out.member));
            response.push_back(Byte(out.member >> 8));
            response.push_back(0xfa);
        }
    }
#endif
};

#ifdef ORBITA_V8_STATIC
__attribute__((used,retain,aligned(16)))
static const char misses_protocol[] = "OBV1:APIMISS0001";
static_assert(sizeof(misses_protocol) - 1 == 16);
constexpr Byte kApiMisses = 0x02;
__attribute__((used,retain,aligned(16)))
static const char site_protocol[] = "OBV1:PROTOSITE01";
static_assert(sizeof(site_protocol) - 1 == 16);
// Bit 15 of the little-endian command count. Counts remain capped at
// 1024 including when this extension is negotiated.
constexpr Byte kApiSite = 0x80;
__attribute__((used,retain,aligned(16)))
static const char read_protocol[] = "OBV1:PROTOREAD01";
static_assert(sizeof(read_protocol) - 1 == 16);
// Bit 14, meaningful only in addition to PROTOSITE01.
constexpr Byte kApiRead = 0x40;
__attribute__((used,retain,aligned(16)))
static const char filter_protocol[] = "OBV1:PROTOFILT01";
static_assert(sizeof(filter_protocol) - 1 == 16);
// Bit 13 requests precise refusal reasons within the existing site trailer.
constexpr Byte kApiFilter = 0x20;
#endif
} // namespace orbita
