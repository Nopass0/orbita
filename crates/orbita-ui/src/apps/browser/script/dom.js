// This code runs inside an unprivileged document realm. Its URL parser is
// pure. Native code treats even the bridge's own replies as page data.
(() => {
"use strict";
const win = globalThis;
let doc, nextKey = 1, dirty = false, errors = 0;
let errorSources=null;
const fields = new Map();
// The active document is implicit, including on lazily materialized nodes.
// Other documents have no native handles. Keep their owners across removal,
// and transfer the entire subtree only on a cross-document move.
let otherOwners;
function nodeDocument(node) {
    return node.nodeType===9?node:otherOwners?.get(node) || doc;
}
function owned(node,owner) {
    if(nodeDocument(node)===owner) return node;
    const owners=otherOwners??=new WeakMap();
    for(const n of withShadow(node)) {
        if(owner===doc) {
            owners.delete(n);
            if(roots.has(n)) {
                hasPageShadow=true;
                if(handles instanceof InitialTree) handles.expand(n.host);
            }
            // The original native subtree may have changed while away, even
            // if both moves happened between two publications.
            if(handles instanceof InitialTree && handles.initial(n)) handles.missing[n._key]=1;
        } else {
            owners.set(n,owner);
            if(n===focusedNode) { doc.activeElement=focusedNode=null; focus=0; }
            if(fields.size) fields.delete(n._key);
            if(canvasChanges.size) canvasChanges.delete(n);
        }
        const entries=attrLists.get(n);
        if(entries) for(const entry of entries) if(entry.node) owned(entry.node,owner);
        if(n instanceof HTMLTemplateElement && n._content) owned(n._content,owner);
    }
    return node;
}
let baseVersion=0, classVersion=0, hasShadow=false;
// Small changes to connected text and attributes can be sent without
// serializing the entire document. Structural edits retain the full path.
let incremental=false, staged=false;
const edits=new Map();
function mark(node,attribute) {
    if(handles instanceof InitialTree) {
        handles.modified(node,attribute);
        if(!node.isConnected) return;
    }
    if(node.localName==="base") baseVersion++;
    if(dirty || otherOwners?.has(node)) return;
    if(!incremental) {dirty=true;return;}
    if(handles.get(node._key)!==node) {
        if(node.isConnected) dirty=true;
        return;
    }
    edits.set(node._key,node);
    if(edits.size>32) dirty=true;
}
const empty = new Set("area base br col embed hr img input link meta param source track wbr".split(" "));
const raw = new Set("script style title textarea iframe template xmp noembed".split(" "));
const stringify = JSON.stringify;
const string = v => String(v);
const words = s => s.match(/\S+/g) || [];
const dashed = s => s.replace(/[A-Z]/g, c => "-" + c.toLowerCase());
const camel = s => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
class NodeList extends Array {
    static get [Symbol.species]() { return Array; }
    item(i) { return this[i] || null; }
}
const list = a => Object.setPrototypeOf(a,NodeList.prototype);
const escape = v => string(v).replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;").replace(/"/g,"&quot;");
// The build pins the HTML5 table as 52 ASCII buckets. Common references
// and strings without any ampersands keep the table cold.
let namedBuckets;
function namedReference(name) {
    const buckets=namedBuckets??=/* HTML5 character references */{};
    const bucket=buckets[name[0]];
    if(!bucket) return;
    const key="|"+name+":", found=bucket.indexOf(key);
    if(found<0) return;
    const start=found+key.length, end=bucket.indexOf("|",start);
    const code=bucket.slice(start,end<0?undefined:end);
    const comma=code.indexOf(",");
    return comma<0?String.fromCodePoint(parseInt(code,16)):
        String.fromCodePoint(parseInt(code.slice(0,comma),16),parseInt(code.slice(comma+1),16));
}
const c1="\u20ac\u0081\u201a\u0192\u201e\u2026\u2020\u2021\u02c6\u2030\u0160\u2039\u0152\u008d\u017d\u008f\u0090\u2018\u2019\u201c\u201d\u2022\u2013\u2014\u02dc\u2122\u0161\u203a\u0153\u009d\u017e\u0178";
function decode(s,attribute=false) {
    return s.replace(/&(#(?:[0-9]+|[xX][\da-fA-F]+);?|[A-Za-z][A-Za-z0-9]{0,30};?)/g,(m,x,at)=>{
        switch(x) {
            case "amp;":return "&";
            case "lt;":return "<";
            case "gt;":return ">";
            case "quot;":return '"';
            case "apos;":return "'";
            case "nbsp;":return "\u00a0";
        }
        if(x[0]==="#") {
            const n=x[1]==="x" || x[1]==="X"?parseInt(x.slice(2),16):parseInt(x.slice(1),10);
            if(!n || n>0x10ffff || (n>=0xd800 && n<=0xdfff)) return "\ufffd";
            return n>=128 && n<160?c1[n-128]:String.fromCodePoint(n);
        }
        if(x.endsWith(";")) {
            const value=namedReference(x);
            if(value!==undefined) return value;
        }
        // Only legacy names can omit ';'. In an attribute a following
        // alphanumeric or '=' prevents this fallback (e.g. a URL query).
        for(let len=Math.min(x.length,6);len;--len) {
            if(attribute && /[A-Za-z0-9=]/.test(s[at+1+len]||"")) break;
            const value=namedReference(x.slice(0,len));
            if(value!==undefined) return value+x.slice(len);
        }
        return m;
    });
}
// One count per existing DOM error. No property, value, stack or source text.
// console.error, console.assert, event, timer/RAF, component, observer, other.
function reportDomFailure(site) {
    errors++;
    if(errorSources && errors<=65535) errorSources[site]++;
}
function safe(fn,site=6,eventKey=null) {
    try { return fn(); }
    catch (error) {
        reportDomFailure(site);
        // The handler key is already resolved. Never inspect an event a
        // second time, the thrown value or an arbitrary page property.
        if(site===2 && requestCounters) countRequest(
            eventKey==="onload"?14:eventKey==="onerror"?15:eventKey==="onmessage"?16:
            eventKey==="onDOMContentLoaded" || eventKey==="onreadystatechange"?17:18);
        recordConsole(4,[error]);
    }
}

// The factory creates uninitialized events. Track the state privately so a
// script cannot enable dispatch by assigning to a public property.
const uninitializedEvents = new WeakSet();
const trustedEvents = new WeakSet();
// Reuse a private descriptor. Event creation can run after a page has
// installed writable or value on Object.prototype or replaced defineProperty.
const defineEventField=Object.defineProperty;
function trustedFlag() { return trustedEvents.has(this); }
const trustedDescriptor={__proto__:null,get:trustedFlag,enumerable:true};
class Event {
    constructor(type, init = {}) {
        init ??= {};
        if (!arguments.length) throw TypeError("Expected an event type");
        this.type = `${type}`;
        this.bubbles = !!init.bubbles;
        this.composed = !!init.composed;
        this.cancelable = !!init.cancelable;
        this.defaultPrevented = false;
        this.timeStamp = now;
        this.target = this.currentTarget = null;
        this.eventPhase = 0;
        defineEventField(this,"isTrusted",trustedDescriptor);
        this.cancelBubble = this.immediate = false;
    }
    preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
    stopPropagation() { this.cancelBubble = true; }
    stopImmediatePropagation() { this.stopPropagation(); this.immediate = true; }
    composedPath() { return route(this); }
    initEvent(name, bubbles, cancelable) {
        if (!(this instanceof Event) || !arguments.length) throw TypeError("Expected event and type");
        name = `${name}`;
        if (eventRoutes.has(this)) return;
        this.type = name;
        this.bubbles = !!bubbles;
        this.cancelable = !!cancelable;
        this.defaultPrevented = this.cancelBubble = this.immediate = false;
        this.target = this.currentTarget = null;
        this.eventPhase = 0;
        trustedEvents.delete(this);
        uninitializedEvents.delete(this);
    }
    get returnValue() { return !this.defaultPrevented; }
    set returnValue(v) { if (!v) this.preventDefault(); }
}
// CSS events are distinct Event interfaces. Their IDL attributes are
// read-only, including when a script reuses an event with initEvent().
const animationInfo = new WeakMap(), transitionInfo = new WeakMap();
function cssEventString(value) { return value === undefined ? "" : `${value}`; }
function elapsedSeconds(value) {
    const seconds = value === undefined ? 0 : +value;
    if (!Number.isFinite(seconds)) throw TypeError("Expected a finite duration");
    return seconds;
}
function eventOptions(init) {
    if (init != null && typeof init !== "object" && typeof init !== "function")
        throw TypeError("Expected an event dictionary");
    return init ?? {};
}
class AnimationEvent extends Event {
    constructor(type, init = {}) {
        if (!arguments.length) throw TypeError("Expected an event type");
        super(type, eventOptions(init));
        animationInfo.set(this, {
            animationName: cssEventString(init?.animationName),
            elapsedTime: elapsedSeconds(init?.elapsedTime),
            pseudoElement: cssEventString(init?.pseudoElement)
        });
    }
    get [Symbol.toStringTag]() { return "AnimationEvent"; }
}
class TransitionEvent extends Event {
    constructor(type, init = {}) {
        if (!arguments.length) throw TypeError("Expected an event type");
        super(type, eventOptions(init));
        transitionInfo.set(this, {
            elapsedTime: elapsedSeconds(init?.elapsedTime),
            propertyName: cssEventString(init?.propertyName),
            pseudoElement: cssEventString(init?.pseudoElement)
        });
    }
    get [Symbol.toStringTag]() { return "TransitionEvent"; }
}
for (const [ctor, info, field] of [[AnimationEvent, animationInfo, "animationName"],
                                    [TransitionEvent, transitionInfo, "propertyName"]]) {
    for (const key of [field, "elapsedTime", "pseudoElement"]) {
        Object.defineProperty(ctor.prototype, key, {
            enumerable: true, configurable: true,
            get() {
                const record = info.get(this);
                if (!record) throw TypeError("Incompatible event");
                return record[key];
            }
        });
    }
}
class CustomEvent extends Event {
    constructor(type, init = {}) {
        super(type, init);
        this.detail = init?.detail ?? null;
    }
    initCustomEvent(name, bubbles = false, cancelable = false, detail = null) {
        if (!(this instanceof CustomEvent) || !arguments.length) throw TypeError("Expected custom event and type");
        name = `${name}`;
        if (eventRoutes.has(this)) return;
        Event.prototype.initEvent.call(this, name, bubbles, cancelable);
        this.detail = detail;
    }
}
class UIEvent extends Event {
    constructor(type, init = {}) {
        super(type, init);
        this.detail = Number(init?.detail) | 0;
        this.view = init?.view ?? null;
    }
    initUIEvent(name, bubbles = false, cancelable = false, view = null, detail = 0) {
        if (!(this instanceof UIEvent) || !arguments.length) throw TypeError("Expected UI event and type");
        name = `${name}`;
        if (view !== null && view !== win) throw TypeError("Expected a window");
        const count = detail | 0;
        if (eventRoutes.has(this)) return;
        Event.prototype.initEvent.call(this, name, bubbles, cancelable);
        this.view = view;
        this.detail = count;
    }
}
class FocusEvent extends UIEvent {
    constructor(type,options={}) {
        super(type,options);
        this.relatedTarget=options?.relatedTarget ?? null;
    }
}
class KeyboardEvent extends UIEvent {
    constructor(type,options={}) {
        super(type,options);
        options ??= {};
        this.key=string(options.key||"");
        this.code=string(options.code||"");
        this.keyCode=this.which=Number(options.keyCode)||0;
        this.location=Number(options.location)||0;
        this.isComposing=!!options.isComposing;
        for(const k of ["shiftKey","altKey","ctrlKey","metaKey","repeat"]) this[k]=!!options[k];
    }
    getModifierState(key) {
        return key==="Shift" ? this.shiftKey : key==="Control" ? this.ctrlKey :
            key==="Alt" ? this.altKey : key==="Meta" ? this.metaKey : false;
    }
}
class MouseEvent extends UIEvent {
    constructor(type, init = {}) {
        super(type, init);
        init ??= {};
        this.clientX = this.x = Number(init.clientX) || 0;
        this.clientY = this.y = Number(init.clientY) || 0;
        this.pageX = this.clientX + (this.view?.scrollX || 0);
        this.pageY = this.clientY + (this.view?.scrollY || 0);
        this.screenX = Number(init.screenX) || 0;
        this.screenY = Number(init.screenY) || 0;
        this.relatedTarget = init.relatedTarget ?? null;
        for (const k of ["shiftKey","altKey","ctrlKey","metaKey"]) this[k]=!!init[k];
        this.button = init.button || 0;
        this.buttons = init.buttons || 0;
    }
}
const wheelInfo = new WeakMap();
function wheelDelta(value) {
    const delta = value === undefined ? 0 : +value;
    if (!Number.isFinite(delta)) throw TypeError("Expected a finite wheel delta");
    return delta;
}
class WheelEvent extends MouseEvent {
    constructor(type, init = {}) {
        if (!arguments.length) throw TypeError("Expected an event type");
        super(type, eventOptions(init));
        wheelInfo.set(this, {
            deltaMode: init?.deltaMode >>> 0,
            deltaX: wheelDelta(init?.deltaX),
            deltaY: wheelDelta(init?.deltaY),
            deltaZ: wheelDelta(init?.deltaZ)
        });
    }
    get [Symbol.toStringTag]() { return "WheelEvent"; }
}
for (const field of ["deltaX","deltaY","deltaZ","deltaMode"]) {
    Object.defineProperty(WheelEvent.prototype, field, {
        enumerable:true, configurable:true,
        get() {
            const info = wheelInfo.get(this);
            if (!info) throw TypeError("Expected a wheel event");
            return info[field];
        }
    });
}
for (const [field,value] of [["DOM_DELTA_PIXEL",0],["DOM_DELTA_LINE",1],["DOM_DELTA_PAGE",2]]) {
    for (const target of [WheelEvent,WheelEvent.prototype])
        Object.defineProperty(target, field, {value,enumerable:true});
}
class PointerEvent extends MouseEvent {
    constructor(type, init = {}) {
        if (!arguments.length) throw TypeError("Expected an event type");
        super(type, init);
        init ??= {};
        this.pointerId = Number(init.pointerId) | 0;
        this.pointerType = string(init.pointerType ?? "");
        this.isPrimary = !!init.isPrimary;
        this.width = Number(init.width ?? 1);
        this.height = Number(init.height ?? 1);
        this.pressure = Number(init.pressure ?? (this.buttons ? 0.5 : 0));
        this.tangentialPressure = Number(init.tangentialPressure) || 0;
        this.tiltX = Number(init.tiltX) | 0;
        this.tiltY = Number(init.tiltY) | 0;
        this.twist = Number(init.twist) | 0;
    }
    get [Symbol.toStringTag]() { return "PointerEvent"; }
}
// The inherited Window methods also support calls through a bare global
// identifier. Keep window listeners private and shared by all call paths.
function eventReceiver(receiver) {
    if(receiver==null || receiver===win) return win;
    if(!(receiver instanceof EventTarget) || receiver===Window.prototype || receiver instanceof Window)
        throw TypeError("Illegal invocation");
    return receiver;
}
// Signal subscriptions belong to individual listener records. In particular,
// aborting an older registration must not remove a later reuse of the same
// callback. Abort steps run before, and independently of, the abort event.
const signalStates=new WeakMap(), listenerSignals=new WeakMap();
function signalState(signal) {
    const state=signalStates.get(signal);
    if(!state) throw TypeError("Expected an AbortSignal");
    return state;
}
function removeListener(owner,type,entry) {
    if(entry.removed) return;
    entry.removed=true;
    const hook=listenerSignals.get(entry);
    if(hook) {
        hook.delete(entry);
        listenerSignals.delete(entry);
    }
    const group=owner._listeners?.get(type);
    const at=group?.indexOf(entry)??-1;
    if(at>=0) group.splice(at,1);
    if(type==="change" && !group?.length && observations.has(owner) && !owner.onchange)
        observations.delete(owner);
}
class EventTarget {
    constructor() { this._listeners = new Map(); }
    addEventListener(name, listener, options=undefined) {
        const receiver=eventReceiver(this);
        const owner=receiver===win?windowEvents:receiver;
        const type=String(name);
        const capture=options===true || !!options?.capture;
        const once=!!options?.once, signal=options?.signal;
        const state=signal==null?null:signalState(signal);
        if(!listener || state?.aborted) return;
        const hooks=state?.steps;
        const target=owner._listeners??=new Map();
        const group=target.get(type);
        if(group && group.some(e=>e.fn===listener && e.capture===capture)) return;
        const entry={fn:listener,capture,once,removed:false};
        if(group) group.push(entry); else target.set(type,[entry]);
        if(hooks) {
            hooks.set(entry,()=>removeListener(owner,type,entry));
            listenerSignals.set(entry,hooks);
        }
    }
    removeEventListener(name, listener, options=undefined) {
        const receiver=eventReceiver(this);
        const owner=receiver===win?windowEvents:receiver;
        const type=String(name);
        const capture=options===true || !!options?.capture;
        const entry=owner._listeners?.get(type)?.find(e=>e.fn===listener && e.capture===capture);
        if(entry) removeListener(owner,type,entry);
    }
    dispatchEvent(ev) { return deliverEvent(this,ev); }
}
// Only the private input channel can supply trusted or activating dispatch.
// A nested script dispatch must not inherit the enclosing click's authority.
function deliverEvent(target,ev,trusted=false,activate=false) {
    const previous=mediaGesture;
    mediaGesture=trusted && activate;
    try {
        const receiver=eventReceiver(target);
        if (eventRoutes.has(ev) || uninitializedEvents.has(ev))
            throw new DOMException("Event in progress or not initialized", "InvalidStateError");
        if (trusted) trustedEvents.add(ev);
        else trustedEvents.delete(ev);
        if(hasShadow && receiver instanceof Node) return dispatchComposed(receiver,ev);
        ev.target = receiver;
        const path = [receiver];
        for (let node = parentOf(receiver); node; node = parentOf(node)) path.push(node);
        if (path.at(-1) === doc) path.push(win);
        eventRoutes.set(ev,path);
        try {
            for (let i = path.length - 1; i > 0 && !ev.cancelBubble; --i)
                notify(path[i], ev, true, 1);
            if (!ev.cancelBubble) {
                notify(receiver, ev, true, 2);
                if (!ev.immediate) notify(receiver, ev, false, 2);
            }
            if (ev.bubbles) for (let i=1; i<path.length && !ev.cancelBubble; ++i)
                notify(path[i], ev, false, 3);
            return !ev.defaultPrevented;
        } finally {
            eventRoutes.delete(ev);
            ev.currentTarget = null;
            ev.eventPhase = 0;
            ev.cancelBubble = ev.immediate = false;
        }
    } finally { mediaGesture=previous; }
}
function notify(node, ev, capture, phase) {
    ev.currentTarget = node; ev.eventPhase = phase;
    const key = "on" + ev.type;
    if (!capture) {
        const handler = node[key];
        const source = node.getAttribute?.(key);
        if (typeof handler === "function") {
            if (safe(() => handler.call(node,ev),2,key) === false) ev.preventDefault();
        } else if (source && handler === undefined && nodeDocument(node)===doc) {
            if (safe(() => Function("event", source).call(node,ev),2,key) === false) ev.preventDefault();
        }
    }
    const target = node === win ? windowEvents : node;
    for (const e of (target._listeners?.get(ev.type) || []).slice()) {
        if (ev.immediate) break;
        if (e.removed || e.capture !== capture) continue;
        if (e.once) removeListener(target,ev.type,e);
        safe(() => typeof e.fn === "function" ? e.fn.call(node,ev) : e.fn.handleEvent(ev),2,key);
    }
}
const windowEvents = new EventTarget();
class Window extends EventTarget {
    constructor(){throw TypeError("Illegal constructor");}
}
exposeInterface(Window);
Object.setPrototypeOf(win,Window.prototype);
// A host's configurable "global" tag would otherwise mask Window's.
if(Object.getOwnPropertyDescriptor(win,Symbol.toStringTag)?.configurable)
    delete win[Symbol.toStringTag];

function* descendants(root) {
    const stack = root.childNodes.slice().reverse();
    while (stack.length) {
        const n = stack.pop();
        yield n;
        for (let i=n.childNodes.length-1;i>=0;--i) stack.push(n.childNodes[i]);
    }
}
// Reuse parsed selectors across DOM scans. Predicates consult live attributes,
// the current tree and form state, so mutations never invalidate a result cache.
// String selectors only visit elements. Resume at the next sibling on
// return from a child list, without materializing an array of descendants
// or suspending a generator for every text and comment node.
function selectWithin(root,test,id,out) {
    const stack=[];
    let items=root.childNodes,i=0;
    for(;;) {
        while(i<items.length) {
            const el=items[i++];
            if(el.nodeType!==1) continue;
            if(test?test(el):el._attrs.get("id")===id) {
                if(!out) return el;
                out.push(el);
            }
            if(el.childNodes.length) {
                stack.push(items,i);
                items=el.childNodes;
                i=0;
            }
        }
        if(!stack.length) return null;
        i=stack.pop();items=stack.pop();
    }
}
// Keep a small index for repeated document lookups, including misses.
// Fragments, shadow trees and element scopes always walk their own tree.
const documentIds=new Map();
const MAX_IDS=64;
const MAX_ID_LENGTH=128;
const selectorCache=new Map();
const selectorKeys=new WeakMap();
const noMatch=()=>false;
function compound(token) {
    const parts=token.match(/(?:\[[^\]]+\]|:[\w-]+(?:\([^()]*\))?|[.#]?[\w\u0080-\uffff-]+|\*)/g);
    if(!parts || parts.join("")!==token) return noMatch;
    const tests=[];
    for(const part of parts) {
        if(part==="*") continue;
        const term=part.slice(1);
        if(part[0]==="#") tests.push(el=>el._attrs.get("id")===term);
        else if(part[0]===".") tests.push(el=>{
            // Most elements do not have a class. Avoid allocating a
            // DOMTokenList for them or splitting a single matching token.
            const value=el._attrs.get("class");
            return value===term || (!!value && value.length>term.length && el.classList.contains(term));
        });
        else if(part[0]==="[") {
            const m=/^\[\s*([\w:-]+)\s*(?:([|*$^~]?=)\s*(?:"([^"]*)"|'([^']*)'|([^\s\]]+))\s*([iIsS])?)?\s*\]$/.exec(part);
            if(!m) return noMatch;
            const key=m[1].toLowerCase(), op=m[2], insensitive=m[6]?.toLowerCase()==="i";
            let pattern=m[3]??m[4]??m[5];
            if(insensitive) pattern=pattern.toLowerCase();
            tests.push(el=>{
                let value=el._attrs.get(key);
                if(value===undefined) return false;
                if(!op) return true;
                if(insensitive) value=value.toLowerCase();
                if(op==="=") return value===pattern;
                if(op==="|=") return value===pattern || value.startsWith(pattern+"-");
                if(pattern==="") return false;
                if(op==="^=") return value.startsWith(pattern);
                if(op==="$=") return value.endsWith(pattern);
                if(op==="*=") return value.includes(pattern);
                // The common single-token value doesn't need a temporary array.
                if(value===pattern) return !/\s/.test(pattern);
                return value.length>pattern.length && value.includes(pattern) &&
                    words(value).includes(pattern);
            });
        } else if(part[0]!==":") {
            const tag=part.toLowerCase();
            tests.push(el=>el.localName===tag);
        } else if(/^(?:not|is|where)\(/.test(term)) {
            const alternatives=term.slice(term.indexOf("(")+1,-1).split(",").map(v=>compound(v.trim()));
            const positive=!term.startsWith("not(");
            tests.push(el=>alternatives.some(fn=>fn(el))===positive);
        } else if(term.startsWith("nth-child(")) {
            const nth=term.slice(10,-1).trim();
            const formula=/^([+-]?\d*)n\s*([+-]?\s*\d+)?$/.exec(nth);
            const odd=nth==="odd" || nth==="even";
            const step=odd?2:!formula?0:(formula[1]==="-"?-1:formula[1]==="+"?1:Number(formula[1]||1));
            const offset=odd?(nth==="odd"?1:0):formula?Number((formula[2]||"0").replace(/\s/g,"")):Number(nth);
            tests.push(el=>{
                let index=1;
                for(let n=el.previousElementSibling;n;n=n.previousElementSibling) index++;
                return !step?index===offset:(index-offset)/step>=0 && (index-offset)%step===0;
            });
        } else {
            const condition={
                target:el=>el===fragmentTarget(),
                checked:el=>el.checked || el.selected, disabled:el=>el.disabled,
                enabled:el=>!el.disabled, root:el=>el===nodeDocument(el).documentElement, focus:el=>el===focusedNode || el===doc.activeElement,
                "first-child":el=>!el.previousElementSibling, "last-child":el=>!el.nextElementSibling,
                "only-child":el=>!el.nextElementSibling && !el.previousElementSibling,
                empty:el=>!el._raw && !el.childNodes.some(n=>n.nodeType===1 || isText(n) && n._raw)
            };
            if(!Object.hasOwn(condition,term)) return noMatch;
            tests.push(condition[term]);
        }
    }
    if(tests.length===1) return tests[0];
    return el=>tests.every(test=>test(el));
}
function selectorKey(terminal) {
    const key=/^([.#]?[\w-]+)(?=$|[.#:\[])|^\[\s*([\w:-]+)(?=[\s|*~$^=\]])/.exec(terminal);
    if(!key) return;
    const name=key[1];
    return !name?"["+key[2].toLowerCase():
        name[0]==="." || name[0]==="#"?name:":"+name.toLowerCase();
}
function selectorPlan(source) {
    source=string(source);
    const cached=selectorCache.get(source);
    if(cached) return cached;
    if(!source.length || source.length>2048) return noMatch;
    // Recognise the common single-compound path without splitting a selector
    // at spaces or punctuation inside quoted attribute values.
    let result, terminal=source, alternatives;
    if(!/[\s,>+~]/.test(source) || /^\[[^\]]+\]$/.test(source))
        result=compound(source);
    else {
        const tokens=source.match(/(?:\[[^\]]+\]|\([^()]*\)|[^\s[\](),>+~])+|[>,+~]|\s+/g);
        if(!tokens || tokens.join("")!==source || tokens.length>96) return noMatch;
        const groups=[];
        let chain=[],relation=" ";
        for(const token of tokens) {
            if(!token.trim()) continue;
            if(token===","){
                if(!chain.length) return noMatch;
                (alternatives??=[]).push(terminal);
                groups.push(chain);chain=[];relation=" ";
            }else if(token===">" || token==="+" || token==="~") {
                if(!chain.length || relation!==" ") return noMatch;
                relation=token;
            }else{
                if(chain.length>=24) return noMatch;
                terminal=token;
                chain.push([compound(token),relation]);
                relation=" ";
            }
        }
        if(!chain.length || relation!==" ") return noMatch;
        groups.push(chain);
        if(alternatives) alternatives.push(terminal);
        result=el=>{
            let remaining=2048;
            function branch(node,group,i) {
                if(--remaining<0 || !group[i][0](node)) return false;
                if(!i) return true;
                const op=group[i][1], sibling=op==="+" || op==="~";
                while(remaining>0) {
                    node=sibling?node.previousElementSibling:node.parentElement;
                    if(!node) return false;
                    if(branch(node,group,i-1)) return true;
                    if(op===">" || op==="+") return false;
                }
                return false;
            }
            return groups.some(group=>branch(el,group,group.length-1));
        };
    }
    // A comma-separated selector uses the union of the mandatory keys
    // from the last compound of each chain. An unkeyed alternative must
    // fall back to an ordinary walk, otherwise it could drop a match.
    if(result!==noMatch && terminal) {
        if(alternatives) {
            const keys=alternatives.map(selectorKey);
            if(keys.every(Boolean)) selectorKeys.set(result,keys);
        } else {
            const key=selectorKey(terminal);
            if(key) selectorKeys.set(result,key);
        }
    }
    if(selectorCache.size>=96) selectorCache.delete(selectorCache.keys().next().value);
    selectorCache.set(source,result);
    return result;
}
function matches(el,selector) { return !!selectorPlan(selector)(el); }
// Text and CDATASection share the Text interface. normalize() alone
// merges only *exclusive* Text nodes and must preserve CDATA boundaries.
function isText(n) { return n.nodeType===3 || n.nodeType===4; }
// Comments and processing instructions expose mutable character data but
// contribute no text to ancestors, selections or the native render tree.
function isNonTextData(n) { return n.nodeType===7 || n.nodeType===8; }
function asNode(v) { return v instanceof Node ? v : new Text(v); }
function requireParent(node) {
    if(node instanceof CharacterData || node.nodeType===2 || node.nodeType===10)
        throw new DOMException("Node cannot have children","HierarchyRequestError");
}
function converted(values,parent) {
    if (values.length===1) return asNode(values[0]);
    // Building the fragment moves existing nodes out of their parents.
    requireParent(parent);
    const fragment=owned(new DocumentFragment(),nodeDocument(parent));
    for(const v of values) fragment.appendChild(asNode(v));
    return fragment;
}
function detached(target,node,before=null,replaced=null) {
    if (!(node instanceof Node) || (hasShadow?roots.has(node)||inclusiveContains(node,target):node.contains(target)))
        throw new DOMException("Invalid insertion","HierarchyRequestError");
    if(node.nodeType===2 || node.nodeType===9 || node.nodeType===10 && target.nodeType!==9)
        throw new DOMException("Invalid parent","HierarchyRequestError");
    if(target.nodeType===9) {
        // Validate before removing a doctype or element from another document.
        const items=node.nodeType===11?node.childNodes:[node];
        let element=false, type=false;
        function check(n) {
            if(isText(n) || n.nodeType===1 && element || n.nodeType===10 && (type || element))
                throw new DOMException("Invalid document child","HierarchyRequestError");
            if(n.nodeType===1) element=true;
            if(n.nodeType===10) type=true;
        }
        if(replaced!==target) for(const n of target.childNodes) {
            if(n===before) items.forEach(check);
            if(n!==node && n!==replaced) check(n);
        }
        if(!before) items.forEach(check);
    }
    if(node.nodeType!==11) node.remove();
    owned(node,nodeDocument(target));
    if(node.nodeType!==11) return [node];
    const items=node.childNodes.slice();
    node.childNodes.length=0;
    for (const item of items) setParent(item,null);
    if (items.length) mutation("childList",node,null,null,null,items);
    return items;
}
function changedChildren(target,added,removed,prev,next) {
    const active=nodeDocument(target)===doc;
    if(handles instanceof InitialTree && handles.initial(target)) handles.expand(target);
    if(added.some(n=>n.nodeType===1) || removed.some(n=>n.nodeType===1)) {
        baseVersion++;
        if(active) pendingUpgrades=null;
        if(handles instanceof InitialTree && (active || handles.initial(target)))
            handles.structure(target,added,removed);
        if(active && documentIds.size) documentIds.clear();
    }
    if (active && !dirty && incremental && added.length===1 && removed.length===1 &&
        added[0].nodeType===3 && removed[0].nodeType===3 &&
        handles.get(removed[0]._key)===removed[0] && !handles.has(added[0]._key)) {
        // Preserve JS identities (including MutationRecord.removedNodes).
        // Only their private transport slots exchange ownership.
        const before=removed[0],after=added[0],slot=before._key;
        before._key=after._key;
        after._key=slot;
        handles.set(slot,after);
        if(before._raw!==after._raw || edits.has(slot)) mark(after);
    } else if(active && (handles.get(target._key)===target || target.isConnected)) {
        if(handles instanceof InitialTree) {
            for(const n of removed) if(n.nodeType===3 && handles.initial(n)) {
                handles.originalOrder=false;
                handles.removed.add(n);
            }
            if(target.isConnected) handles.touch(target);
        }
        dirty=true;
    }
    if (hasShadow) invalidateSlots(target);
    if (target._tracks && (target.localName==="video" || target.localName==="audio"))
        captionChildren(target,true);
    if (mutationJobs.size && (added.length || removed.length))
        mutation("childList",target,null,null,added,removed,prev,next);
    if (active && definitions.size && target.isConnected) {
        if(removed.length) reactions(removed,false);
        if(added.length) reactions(added,true);
    }
}
// The public parent is a read-only Web IDL accessor. Keep the tree link
// private even if a page replaces the accessor or shadows it on one node.
// A compact snapshot may store a one-shot resolver until the first read.
const nodeParents=new WeakMap();
const readParent=nodeParents.get.bind(nodeParents), setParent=nodeParents.set.bind(nodeParents);
function parentOf(node) {
    const parent=readParent(node);
    if(typeof parent!=="function") return parent;
    const result=parent();
    // An observable wrapper creation may move the node while resolving.
    if(readParent(node)!==parent) return readParent(node);
    setParent(node,result);
    return result;
}
class Node extends EventTarget {
    constructor(name, type, key) {
        super();
        this._key = key ?? nextKey++;
        this.nodeName = name;
        this.nodeType = type;
        setParent(this,null);
        this.childNodes = list([]);
        this._raw = "";
    }
    get baseURI() { return nodeDocument(this).baseURI; }
    get ownerDocument() { return this.nodeType===9?null:nodeDocument(this); }
    // Legacy Node feature checks have the same result as hasFeature().
    isSupported(feature,version) {
        if(!(this instanceof Node)) throw TypeError("Illegal invocation");
        return true;
    }
    get parentNode() {
        const parent=parentOf(this);
        if(parent===undefined) throw TypeError("Illegal invocation");
        return parent;
    }
    get parentElement() {
        const parent=parentOf(this);
        return parent?.nodeType===1?parent:null;
    }
    get children() { return list(this.childNodes.filter(n => n.nodeType === 1)); }
    get childElementCount() { return this.children.length; }
    get firstChild() { return this.childNodes[0] || null; }
    get lastChild() { return this.childNodes.at(-1) || null; }
    get firstElementChild() { return this.children[0] || null; }
    get lastElementChild() { return this.children.at(-1) || null; }
    get previousSibling() {
        const a=parentOf(this)?.childNodes;
        return a?.[a.indexOf(this)-1] || null;
    }
    get nextSibling() {
        const a=parentOf(this)?.childNodes;
        return a?.[a.indexOf(this)+1] || null;
    }
    get previousElementSibling() {
        let n=this.previousSibling; while (n && n.nodeType !== 1) n=n.previousSibling; return n;
    }
    get nextElementSibling() {
        let n=this.nextSibling; while (n && n.nodeType !== 1) n=n.nextSibling; return n;
    }
    get isConnected() {
        const owner=nodeDocument(this);
        return hasShadow?inclusiveContains(owner,this):owner.contains(this);
    }
    getRootNode(options) {
        let n=this;
        const composed=hasShadow && !!options?.composed;
        for(;;) {
            const parent=composed?inclusiveParent(n):parentOf(n);
            if(!parent) return n;
            n=parent;
        }
    }
    contains(node) {
        if(handles instanceof InitialTree && handles.originalOrder &&
                handles.initial(node) && handles.initial(this))
            return this===doc || (node!==doc && this._key<=node._key && node._key<=handles.end(this._key));
        for (let n=node;n;n=parentOf(n)) if (n === this) return true;
        return false;
    }
    hasChildNodes() { return !!this.childNodes.length; }
    normalize() {
        // Walk in tree order. Keep the first nonempty text node of each
        // run and let ordinary removals report sibling and observer changes.
        const stack=[[this,0]];
        while(stack.length) {
            const frame=stack.at(-1), children=frame[0].childNodes, i=frame[1];
            const node=children[i];
            if(!node) { stack.pop(); continue; }
            if(node.nodeType!==3) {
                frame[1]++;
                if(node.childNodes.length) stack.push([node,0]);
                continue;
            }
            if(!node._raw) { node.remove(); continue; }
            let end=i+1, extra="";
            while(children[end]?.nodeType===3) extra+=children[end++]._raw;
            if(extra) node.appendData(extra);
            while(--end>i) children[i+1].remove();
            frame[1]++;
        }
    }
    appendChild(n) { return this.insertBefore(n,null); }
    insertBefore(n, before) {
        requireParent(this);
        if (before && parentOf(before)!==this) throw Error("NotFoundError");
        if (before===n) return n;
        const items=detached(this,n,before);
        if (!items.length) return n;
        let slot=before?this.childNodes.indexOf(before):this.childNodes.length;
        const prev=this.childNodes[slot-1];
        for(const item of items) {
            if(before) this.childNodes.splice(slot++,0,item);
            else this.childNodes.push(item);
            setParent(item,this);
        }
        changedChildren(this,items,[],prev,before);
        return n;
    }
    removeChild(n) {
        const i=this.childNodes.indexOf(n);
        if (i < 0) throw Error("NotFoundError");
        this.childNodes.splice(i,1);
        setParent(n,null);
        changedChildren(this,[],[n],this.childNodes[i-1],this.childNodes[i]);
        return n;
    }
    replaceChild(n,old) {
        requireParent(this);
        if (parentOf(old)!==this) throw Error("NotFoundError");
        if (n===old) return old;
        const items=detached(this,n,old,old);
        const prev=old.previousSibling,next=old.nextSibling;
        let i=this.childNodes.indexOf(old);
        this.childNodes.splice(i,1);
        setParent(old,null);
        for (const item of items) {
            this.childNodes.splice(i++,0,item);
            setParent(item,this);
        }
        changedChildren(this,items,[old],prev,next);
        return old;
    }
    remove() { parentOf(this)?.removeChild(this); }
    replaceWith(...a) { parentOf(this)?.replaceChild(converted(a,parentOf(this)),this); }
    append(...a) { if (a.length) this.appendChild(converted(a,this)); }
    prepend(...a) { if (a.length) this.insertBefore(converted(a,this),this.firstChild); }
    before(...a) { if (a.length) parentOf(this)?.insertBefore(converted(a,parentOf(this)),this); }
    after(...a) { if (a.length) parentOf(this)?.insertBefore(converted(a,parentOf(this)),this.nextSibling); }
    replaceChildren(...a) {
        requireParent(this);
        const items=a.length?detached(this,converted(a,this),null,this):[];
        const removed=this.childNodes.slice();
        for (const n of removed) setParent(n,null);
        this.childNodes.length=0;
        this._raw="";
        for (const n of items) {this.childNodes.push(n);setParent(n,this);}
        changedChildren(this,items,removed);
    }
    cloneNode(deep=false) {
        const owner=nodeDocument(this);
        return owned(clone(this,deep,owner!==doc),owner);
    }
    get textContent() {
        if(this.nodeType===2) return attributeData(this).value;
        if(this.nodeType===9 || this.nodeType===10) return null;
        if (isText(this) || isNonTextData(this)) return this._raw;
        return this._raw + this.childNodes.map(n => isNonTextData(n) ? "" : n.textContent).join("");
    }
    set textContent(value) {
        if(this.nodeType===2) { this.value=value??""; return; }
        if(this.nodeType===9 || this.nodeType===10) return;
        const s=`${value ?? ""}`;
        if (isText(this) || isNonTextData(this)) {
            setCharacterData(this,s);
        } else if (s) this.replaceChildren(new Text(s));
        else this.replaceChildren();
    }
    get nodeValue() {
        if(this.nodeType===2) return attributeData(this).value;
        return isText(this) || isNonTextData(this) ? this._raw : null;
    }
    set nodeValue(v) { if (this.nodeValue !== null) this.textContent=v; }
    querySelector(selector) {
        if (typeof selector==="string" && /^#[\w-]+$/.test(selector))
            return this.getElementById(selector.slice(1));
        if(handles instanceof InitialTree) {
            const match=handles.select(this,selector);
            if(match!==undefined) return match;
        }
        return selectWithin(this,selectorPlan(selector));
    }
    querySelectorAll(selector) {
        const out=[];
        if(handles instanceof InitialTree) {
            const result=handles.select(this,selector,out);
            if(result!==undefined) return result??list(out);
        }
        selectWithin(this,selectorPlan(selector),null,out);
        return list(out);
    }
    getElementsByTagName(name) { return new MatchingElements(this,name,false); }
    getElementsByClassName(names) { return new MatchingElements(this,names,true); }
    getElementById(id) {
        id=string(id);
        if(!id) return null;
        if(handles instanceof InitialTree && id.length<=MAX_ID_LENGTH) {
            const match=handles.select(this,null,null,id);
            if(match!==undefined) return match;
        }
        if(this!==doc || id.length>MAX_ID_LENGTH) return selectWithin(this,null,id);
        const cached=documentIds.get(id);
        if(cached!==undefined) return cached;
        const result=selectWithin(this,null,id);
        if(documentIds.size>=MAX_IDS) documentIds.clear();
        documentIds.set(id,result);
        return result;
    }
}
Object.assign(Node, {ELEMENT_NODE:1,TEXT_NODE:3,COMMENT_NODE:8,DOCUMENT_NODE:9,DOCUMENT_TYPE_NODE:10,DOCUMENT_FRAGMENT_NODE:11});
for(const target of [Node,Node.prototype]) {
    Object.defineProperty(target,"ATTRIBUTE_NODE",{value:2,enumerable:true});
    Object.defineProperty(target,"CDATA_SECTION_NODE",{value:4,enumerable:true});
    Object.defineProperty(target,"PROCESSING_INSTRUCTION_NODE",{value:7,enumerable:true});
}
Object.defineProperty(Node.prototype,"DOCUMENT_TYPE_NODE",{value:10,enumerable:true});
Object.defineProperty(Node.prototype,"parentNode",{enumerable:true});
// Initial snapshots and fragment clones also use these prototypes. Keep
// the same backing string and mutation path for all character data.
function setCharacterData(node,value) {
    const old=node._raw;
    node._raw=value;
    if(old!==value && isText(node)) mark(node);
    mutation("characterData",node,null,old);
}
function dataAt(node,offset=0) {
    if(!(node instanceof CharacterData)) throw TypeError("Expected character data");
    if(offset>node._raw.length) throw new DOMException("Offset outside node","IndexSizeError");
    return node._raw;
}
function replaceCharacters(node,offset,count,value) {
    const data=dataAt(node,offset);
    setCharacterData(node,data.slice(0,offset)+value+data.slice(offset+count));
}
const characterToken={};
class CharacterData extends Node {
    constructor(token=null,type,value) {
        if(token!==characterToken) throw TypeError("Illegal constructor");
        super(type===3?"#text":"#comment",type);
        this._raw=`${value}`;
    }
    get [Symbol.toStringTag]() { return "CharacterData"; }
    get data() { return dataAt(this); }
    set data(value) {
        if(!(this instanceof CharacterData)) throw TypeError("Expected character data");
        setCharacterData(this,value===null?"":`${value}`);
    }
    get length() { return dataAt(this).length; }
    // Web IDL unsigned long offsets count UTF-16 code units. Convert all
    // arguments before reading the string, since conversion can run script.
    substringData(offset,count) {
        if(arguments.length<2) throw TypeError("Expected offset and count");
        offset>>>=0;
        count>>>=0;
        return dataAt(this,offset).slice(offset,offset+count);
    }
    appendData(value) {
        if(!arguments.length) throw TypeError("Expected data");
        value=`${value}`;
        setCharacterData(this,dataAt(this)+value);
    }
    insertData(offset,value) {
        if(arguments.length<2) throw TypeError("Expected offset and data");
        replaceCharacters(this,offset>>>0,0,`${value}`);
    }
    deleteData(offset,count) {
        if(arguments.length<2) throw TypeError("Expected offset and count");
        replaceCharacters(this,offset>>>0,count>>>0,"");
    }
    replaceData(offset,count,value) {
        if(arguments.length<3) throw TypeError("Expected offset, count and data");
        replaceCharacters(this,offset>>>0,count>>>0,`${value}`);
    }
}
// ChildNode and NonDocumentTypeChildNode are mixed into CharacterData.
// Expose their own descriptors while sharing the tree operations with Node.
for(const name of ["before","after","replaceWith","remove","previousElementSibling","nextElementSibling"])
    Object.defineProperty(CharacterData.prototype,name,Object.getOwnPropertyDescriptor(Node.prototype,name));
Object.assign(win,{CharacterData});
class Text extends CharacterData {
    constructor(value="") { super(characterToken,3,value); }
    get [Symbol.toStringTag]() { return "Text"; }
    splitText(offset) {
        if(!(this instanceof Text) || !arguments.length) throw TypeError("Expected text and offset");
        offset>>>=0;
        const data=dataAt(this,offset), tail=owned(new Text(data.slice(offset)),nodeDocument(this));
        parentOf(this)?.insertBefore(tail,this.nextSibling);
        setCharacterData(this,data.slice(0,offset));
        return tail;
    }
    get wholeText() {
        if(!(this instanceof Text)) throw TypeError("Expected text");
        const siblings=parentOf(this)?.childNodes;
        if(!siblings) return this._raw;
        let i=siblings.indexOf(this), text="";
        while(i>0 && isText(siblings[i-1])) i--;
        while(i>=0 && i<siblings.length && isText(siblings[i])) text+=siblings[i++]._raw;
        return text;
    }
}
class CDATASection extends Text {
    constructor(token=null,data) {
        if(token!==characterToken) throw TypeError("Illegal constructor");
        super(data);
        this.nodeType=4;
        this.nodeName="#cdata-section";
    }
    get [Symbol.toStringTag]() { return "CDATASection"; }
}
const instructionTargets=new WeakMap();
function instructionTarget(node) {
    const target=instructionTargets.get(node);
    if(target===undefined) throw TypeError("Expected a processing instruction");
    return target;
}
class ProcessingInstruction extends CharacterData {
    constructor(token=null,target,data) {
        if(token!==characterToken) throw TypeError("Illegal constructor");
        super(characterToken,7,data);
        this.nodeName=target;
        instructionTargets.set(this,target);
    }
    get target() { return instructionTarget(this); }
    get [Symbol.toStringTag]() { return "ProcessingInstruction"; }
}
Object.defineProperty(ProcessingInstruction.prototype,"target",{enumerable:true});
class Comment extends CharacterData {
    constructor(value="") { super(characterToken,8,value); }
    get [Symbol.toStringTag]() { return "Comment"; }
}
class DocumentFragment extends Node {
    constructor() { super("#document-fragment",11); }
}
