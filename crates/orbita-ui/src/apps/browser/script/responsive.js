// Resolution and CSS viewport changes come from the same layout snapshot.
// Keep only lists with active listeners, with a limit independent of the
// number of transient query objects a script creates.
const observations = new Set();
const probeStyle=win.__orbitaStyle;
delete win.__orbitaStyle;
function mediaMatches(query) {
    if (!query.trim()) return true;
    const flags=(env[2]?1:0)|(env[3]?2:0)|(env[4]?4:0);
    return query.length<=1024 && probeStyle(query,flags,env[0],env[1],env[6]||100);
}
const CSS={
    supports(key,value) {
        if(arguments.length===0) throw new TypeError("Expected CSS condition");
        let condition=string(key);
        if(arguments.length>1) {
            if(!/^[-_a-zA-Z][-_a-zA-Z0-9]*$/.test(condition)) return false;
            condition="("+condition+":"+string(value)+")";
        } else if(/^[-_a-zA-Z][-_a-zA-Z0-9]*\s*:/.test(condition.trim())) {
            condition="("+condition+")";
        }
        return condition.length<=1024 && probeStyle(condition,8,0,0,0);
    },
    escape(value) {
        const text=string(value);
        let encoded="";
        for(let i=0;i<text.length;i++) {
            const c=text.charCodeAt(i);
            if(!c) encoded+="\uFFFD";
            else if(c<32 || c===127 || c>=48&&c<=57&&(i===0||i===1&&text[0]==="-"))
                encoded+="\\"+c.toString(16)+" ";
            else if(c===45 && text.length===1) encoded+="\\-";
            else if(c>=128||c===45||c===95||c>=48&&c<=57||c>=65&&c<=90||c>=97&&c<=122) encoded+=text[i];
            else encoded+="\\"+text[i];
        }
        return encoded;
    }
};
win.CSS=CSS;
class MediaQueryListEvent extends Event {
    constructor(type,init={}) { super(type,init); this.matches=!!init.matches; this.media=init.media??""; }
}
class MediaQueryList extends EventTarget {
    constructor(query) {
        super();
        this._query=string(query);
        this._last=this.matches;
    }
    get matches() { return mediaMatches(this.media); }
    get media() { return this._query; }
    get onchange() { return this._handler ?? null; }
    set onchange(fn) { this._handler=fn; this._sync(); }
    addEventListener(...args) { super.addEventListener(...args); this._sync(); }
    removeEventListener(...args) { super.removeEventListener(...args); this._sync(); }
    addListener(fn) { this.addEventListener("change",fn); }
    removeListener(fn) { this.removeEventListener("change",fn); }
    _sync() {
        if (!this.onchange && !this._listeners?.get("change")?.length) observations.delete(this);
        else if (!observations.has(this) && observations.size<96) {
            this._last=this.matches;
            observations.add(this);
        }
    }
    _check() {
        const next=this.matches;
        if (next===this._last) return;
        this._last=next;
        this.dispatchEvent(new MediaQueryListEvent("change",{media:this.media,matches:next}));
    }
}
function matchMedia(query) { return new MediaQueryList(query); }
Object.assign(win,{MediaQueryList,MediaQueryListEvent,matchMedia});
