// OBV1:RECEIVER001 describes the syntax immediately left of a failed read.
// It cannot prove a receiver's runtime type or distinguish shadowed globals.
#pragma once
#include <algorithm>
#include <cstdint>
#include <iterator>
#include <string_view>
#ifdef ORBITA_V8_STATIC
#include <v8.h>
#endif

namespace orbita {
class ApiReceiver {
    using View = std::string_view;
    using Code = std::uint8_t;
    enum : Code { Unknown, ShortIdentifier, Identifier, Member, Indexed, Group };

    static bool space(char c) {
        return c == ' ' || (c >= '\t' && c <= '\r');
    }
    static void trim_left(View &s) {
        while (!s.empty() && space(s.front())) s.remove_prefix(1);
    }
    static void trim_right(View &s) {
        while (!s.empty() && space(s.back())) s.remove_suffix(1);
    }
    static bool start(char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '$' || c == '_';
    }
    static bool digit(char c) { return c >= '0' && c <= '9'; }
    static bool part(char c) { return start(c) || digit(c); }
    static bool boundary(char c) {
        return space(c) || View("()[]{}+-*/%&|^!~=<>,;:?.").find(c) != View::npos;
    }

    // V8 can point at the property or at its separator. Do not search the
    // surrounding line: an unrelated expression may be one character away.
    static bool access(View &left, View &right, View key, bool end) {
        trim_right(left);
        const bool bracket = right.starts_with('[') || left.ends_with('[');
        if (right.starts_with(bracket ? '[' : '.')) {
            right.remove_prefix(1);
            trim_left(right);
        } else if (left.ends_with(bracket ? '[' : '.')) {
            left.remove_suffix(1);
            trim_right(left);
        } else return false;
        if (left.empty() || left.ends_with('?')) return false;
        if (!bracket) {
            if (!start(key.front()) || !right.starts_with(key)) return false;
            right.remove_prefix(key.size());
            return right.empty() ? end : boundary(right.front());
        }
        // Only a literal subscript. A variable named "length" does not
        // establish which property was accessed, even if the message fits.
        char quote = 0;
        if (right.starts_with('"') || right.starts_with('\'')) {
            quote = right.front();
            right.remove_prefix(1);
        } else if (!std::all_of(key.begin(), key.end(), digit)) return false;
        if (!right.starts_with(key)) return false;
        right.remove_prefix(key.size());
        if (quote) {
            if (!right.starts_with(quote)) return false;
            right.remove_prefix(1);
        }
        trim_left(right);
        if (!right.starts_with(']')) return false;
        right.remove_prefix(1);
        return true;
    }

    static Code receiver(View left, bool begin) {
        if (left.ends_with(']')) return Indexed;
        if (left.ends_with(')')) return Group;
        const auto last = left.size();
        while (!left.empty() && part(left.back())) left.remove_suffix(1);
        const View token(left.data() + left.size(), last - left.size());
        if (token.empty() || !start(token.front())) return Unknown;
        if (left.empty() ? !begin : !boundary(left.back())) return Unknown;
        trim_right(left);
        if (left.empty() && !begin) return Unknown;
        const bool member = left.ends_with('.');
        if (member) {
            left.remove_suffix(1);
            trim_right(left);
            if (left.empty() || left.ends_with('.')) return Unknown;
        }
        Code code = std::size(shapes);
        for (auto name : globals) {
            if (token == name) return code;
            ++code;
        }
        if (!member) return token.size() <= 3 ? ShortIdentifier : Identifier;
        for (auto name : members) {
            if (token == name) return code;
            ++code;
        }
        return Member;
    }

public:
    // Match exactly the reported access, reusing the receiver grammar.
    // On success prefix no longer contains the separator and suffix starts
    // after the dot-property or the complete quoted subscript.
    static bool prototype(View &prefix, View &suffix, bool end) {
        return access(prefix, suffix, "prototype", end);
    }

    // Frozen wire order. Only these categories may leave the worker.
    // Unqualified names are checked against globals only. Member names
    // such as "plugins" can still be recognized on a minified alias.
    static constexpr View shapes[] = {
        "unknown", "short_identifier", "identifier", "member", "indexed", "call_or_group",
    };
    static constexpr View globals[] = {
        "window", "self", "globalThis", "document", "navigator", "screen", "location",
        "history", "performance", "crypto", "customElements", "localStorage",
        "sessionStorage", "indexedDB", "visualViewport", "trustedTypes", "CSS",
        "Node", "Element", "HTMLElement", "Document", "Event", "EventTarget", "ShadowRoot",
        "HTMLTemplateElement", "HTMLMediaElement", "HTMLVideoElement", "CSSStyleSheet",
        "MediaSource", "SourceBuffer", "AudioContext",
    };
    static constexpr View members[] = {
        "plugins", "mimeTypes", "languages", "userAgentData", "brands", "userAgent",
        "connection", "permissions", "serviceWorker", "mediaDevices", "mediaCapabilities",
        "mediaSession", "storage", "clipboard", "orientation", "ancestorOrigins", "frames",
        "documentElement", "head", "body", "currentScript", "scripts", "forms", "images",
        "links", "fonts", "implementation", "defaultView", "activeElement", "styleSheets",
        "adoptedStyleSheets", "cssRules", "sheet", "style", "children", "childNodes",
        "attributes", "classList", "dataset", "ownerDocument", "parentElement", "parentNode",
        "shadowRoot", "contentWindow", "contentDocument", "content", "elements", "options",
        "relList", "textTracks", "audioTracks", "videoTracks", "buffered", "seekable",
        "sourceBuffers", "activeSourceBuffers", "timing", "memory", "subtle", "prototype",
    };
    static constexpr auto count = std::size(shapes) + std::size(globals) + std::size(members);
    static_assert(count <= 255);

    // The caller supplies the exact key stripped from a bounded, inert
    // "read_undefined" message. Positions and offsets are UTF-16 code units.
    template<typename Copy>
    static Code classify(View key, int length, int position, Copy copy) {
        if (position <= 0 || position >= length || key.empty() || key.size() > 63 ||
            !std::all_of(key.begin(), key.end(), part)) return Unknown;
        constexpr int before = 128, after = 64;
        const int left = std::min(position, before);
        const int right = std::min(length - position, after);
        std::uint16_t units[before + after];
        copy(position - left, left + right, units);
        // Preserve offsets. Non-ASCII is neither an identifier nor a safe
        // token boundary. Never truncate UTF-16 code units to low bytes.
        char ascii[before + after];
        for (int i = 0; i < left + right; ++i)
            ascii[i] = units[i] < 128 ? char(units[i]) : '\x7f';
        View prefix(ascii, left), suffix(ascii + left, right);
        if (!access(prefix, suffix, key, right == length - position)) return Unknown;
        return receiver(prefix, left == position);
    }

#ifdef ORBITA_V8_STATIC
    static Code observe(v8::Isolate *vm, v8::Local<v8::Context> ctx,
                        const v8::TryCatch &caught, View key) {
        using NoScript = v8::Isolate::DisallowJavascriptExecutionScope;
        NoScript guard(vm, NoScript::THROW_ON_FAILURE);
        v8::HandleScope local(vm);
        const auto message = caught.Message();
        v8::Local<v8::String> source;
        if (message.IsEmpty() || !message->GetSource(ctx).ToLocal(&source)) return Unknown;
        return classify(key, source->Length(), message->GetStartPosition(),
            [&](int offset, int size, std::uint16_t *out) {
                source->Write(vm, offset, size, out);
            });
    }
#endif
};
} // namespace orbita
