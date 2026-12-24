// Resolution and CSS viewport changes come from the same layout snapshot.
// Keep only lists with active listeners, with a limit independent of the
// number of transient query objects a script creates.
const observations = new Set();
function mediaMatches(query) {
    return query.split(",").some(group => {
        group=group.toLowerCase().trim();
        const negate=group.startsWith("not ");
        const active=group.replace(/^(?:not|only)\s+/,"").split(/\s+and\s+/).every(part=>{
            const match=/^\(\s*([\w-]+)\s*:\s*([\w.-]+)\s*\)$/.exec(part);
            if (!match) return /^(all|screen)$/.test(part.trim());
            const [,key,v]=match;
            if (key==="prefers-color-scheme") return (env[2]?"dark":"light")===v;
            if (key==="prefers-reduced-motion") return (env[4]?"reduce":"no-preference")===v;
            if (key==="pointer" || key==="any-pointer") return (env[3]?"coarse":"fine")===v;
            if (key==="hover" || key==="any-hover") return (env[3]?"none":"hover")===v;
            if (key==="orientation") return (env[0]>env[1]?"landscape":"portrait")===v;
            const compare=(n,target)=>key.startsWith("min-")?n>=target:key.startsWith("max-")?n<=target:Math.abs(n-target)<0.001;
            if (/^((min|max)-)?(width|height)$/.test(key) && /^(\d*\.)?\d+(px|rem|em)?$/.test(v))
                return compare(env[key.endsWith("width")?0:1],parseFloat(v)*(v.endsWith("em")?16:1));
            if (/^((min|max)-)?resolution$/.test(key) && /^(\d*\.)?\d+(x|dppx|dpi|dpcm)$/.test(v))
                return compare(win.devicePixelRatio,parseFloat(v)*(v.endsWith("dpi")?1/96:v.endsWith("dpcm")?2.54/96:1));
            return false;
        });
        return active!==negate;
    });
}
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
