// Observers use the actual CSS geometry produced by native layout. No polling
// timer is installed. The bridge requests further snapshots only while a
// viewport observer or a scroll listener exists.
const layoutJobs=new Set();
let scheduledLayout=false, nextScroll=null;
function wantsScroll() {
    for(const job of layoutJobs) if(job instanceof IntersectionObserver) return true;
    return typeof win.onscroll==="function" ||
        typeof doc.onscroll==="function" || !!windowEvents._listeners.get("scroll")?.length ||
        !!doc._listeners?.get("scroll")?.length;
}
function scrollRequest(value,relative) {
    const top=Number(value);
    if (!Number.isFinite(top)) return;
    nextScroll=Math.round(Math.max(0,Math.min(10_000_000,
        top+(relative?(nextScroll??win.scrollY):0))));
}
function scrollTo(left,top) {
    scrollRequest(typeof left==="object"?left?.top:top,false);
}
function scrollBy(left,top) {
    scrollRequest(typeof left==="object"?left?.top:top,true);
}
function scheduleLayout(scrollOnly=false) {
    if (scheduledLayout || !layoutJobs.size) return;
    scheduledLayout=true;
    enqueueMicrotask(()=>{
        scheduledLayout=false;
        for (const job of Array.from(layoutJobs)) {
            if (!scrollOnly || job instanceof IntersectionObserver) safe(()=>job._deliver());
        }
    });
}
function track(observer,target) {
    if (!(target instanceof Element)) throw TypeError("Expected an element");
    if ((!layoutJobs.has(observer) && layoutJobs.size>=64) ||
        (!observer._targets.has(target) && observer._targets.size>=128))
        throw RangeError("Layout observer limit");
    layoutJobs.add(observer);
    scheduleLayout();
}
class DOMRectReadOnly {
    constructor(x=0,y=0,width=0,height=0) {
        this.x=Number(x); this.y=Number(y); this.width=Number(width); this.height=Number(height);
    }
    get top() {return Math.min(this.y,this.y+this.height);}
    get bottom() {return Math.max(this.y,this.y+this.height);}
    get left() {return Math.min(this.x,this.x+this.width);}
    get right() {return Math.max(this.x,this.x+this.width);}
    static fromRect(r={}) {return new this(r.x,r.y,r.width,r.height);}
    toJSON() {
        const {x,y,width,height,top,left,bottom,right}=this;
        return {x,y,width,height,top,left,bottom,right};
    }
}
class DOMRect extends DOMRectReadOnly {}
class ResizeObserverEntry {
    constructor(target,dims) {
        const [, ,w=0,h=0,x=0,y=0,cw=w,ch=h]=dims;
        const size=(inlineSize,blockSize)=>[{inlineSize,blockSize}];
        this.target=target;
        this.contentRect=new DOMRectReadOnly(x,y,cw,ch);
        this.contentBoxSize=size(cw,ch);
        this.borderBoxSize=size(w,h);
        this.devicePixelContentBoxSize=size(Math.round(cw*win.devicePixelRatio),Math.round(ch*win.devicePixelRatio));
    }
}
class ResizeObserver {
    constructor(fn) {
        if(typeof fn!=="function") throw TypeError("Expected a resize callback");
        this._fn=fn;
        this._targets=new Map();
    }
    observe(target,options={}) {
        const box=options.box??"content-box";
        if(!["content-box","border-box","device-pixel-content-box"].includes(box)) throw TypeError("Unknown observer box");
        track(this,target);
        if (this._targets.get(target)?.box!==box) this._targets.set(target,{box});
    }
    unobserve(target) { this._targets.delete(target); if(!this._targets.size) layoutJobs.delete(this); }
    disconnect() { this._targets.clear(); layoutJobs.delete(this); }
    _deliver() {
        const entries=[];
        for (const [target,state] of this._targets) {
            const dims=target.isConnected?geometry.get(target._key):null;
            if (!dims && !state.size) continue;
            const entry=new ResizeObserverEntry(target,dims||[]);
            const box=state.box==="border-box"?entry.borderBoxSize:
                state.box==="device-pixel-content-box"?entry.devicePixelContentBoxSize:entry.contentBoxSize;
            const [size]=box;
            if(state.size?.inlineSize===size.inlineSize && state.size?.blockSize===size.blockSize) continue;
            state.size={...size};
            entries.push(entry);
        }
        if(entries.length) this._fn(entries,this);
    }
}
function margins(input) {
    const parts=words(string(input));
    if(!parts.length || parts.length>4 || !parts.every(p=>/^-?(\d*\.)?\d+(px|%)$/.test(p) && Number.isFinite(parseFloat(p))))
        throw new DOMException("Invalid root margin","SyntaxError");
    const [top,right=top,bottom=top,left=right]=parts;
    return [top,right,bottom,left];
}
class IntersectionObserverEntry {
    constructor(target,bounds,root) {
        const rect=target.getBoundingClientRect();
        const x=Math.max(rect.left,bounds.left), y=Math.max(rect.top,bounds.top);
        const w=Math.min(rect.right,bounds.right)-x, h=Math.min(rect.bottom,bounds.bottom)-y;
        this.time=now;
        this.target=target;
        this.rootBounds=bounds;
        this.boundingClientRect=rect;
        this.isIntersecting=target.isConnected && geometry.has(target._key) &&
            (!root || root.contains(target)) && w>=0 && h>=0;
        this.intersectionRect=this.isIntersecting?new DOMRectReadOnly(x,y,w,h):new DOMRectReadOnly();
        const area=rect.width*rect.height;
        this.intersectionRatio=!this.isIntersecting?0:area>0?w*h/area:1;
    }
}
class IntersectionObserver {
    constructor(fn,options={}) {
        if(typeof fn!=="function") throw TypeError("Expected an intersection callback");
        this.root=options.root??null;
        if(this.root!==null && this.root!==doc && !(this.root instanceof Element))
            throw TypeError("Invalid root");
        this._margins=margins(options.rootMargin??"0px");
        this.rootMargin=this._margins.join(" ");
        const values=options.threshold??0;
        const thresholds=(Array.isArray(values)?values:[values]).map(Number);
        if(thresholds.length>128 || !thresholds.every(v=>v>=0 && v<=1)) throw RangeError("Invalid threshold");
        if(!thresholds.length) thresholds.push(0);
        this.thresholds=Object.freeze(Array.from(new Set(thresholds)).sort((a,b)=>a-b));
        this._fn=fn;
        this._targets=new Map();
        this._pending=[];
    }
    observe(target) {
        track(this,target);
        if(!this._targets.has(target)) this._targets.set(target,null);
    }
    unobserve(target) { this._targets.delete(target); if(!this._targets.size) layoutJobs.delete(this); }
    disconnect() { this._targets.clear(); layoutJobs.delete(this); }
    takeRecords() { return this._pending.splice(0); }
    _deliver() {
        const r=this.root && this.root!==doc?this.root.getBoundingClientRect():
            new DOMRectReadOnly(0,0,win.innerWidth,win.innerHeight);
        const [t,right,b,l]=this._margins.map(p=>parseFloat(p)*(p.endsWith("%")?r.width/100:1));
        const bounds=new DOMRectReadOnly(r.x-l,r.y-t,Math.max(0,r.width+l+right),Math.max(0,r.height+t+b));
        for(const [target,last] of this._targets) {
            const entry=new IntersectionObserverEntry(target,bounds,this.root);
            const threshold=this.thresholds.findIndex(n=>n>entry.intersectionRatio);
            if(last?.threshold===threshold && last.inside===entry.isIntersecting) continue;
            this._targets.set(target,{threshold,inside:entry.isIntersecting});
            this._pending.push(entry);
        }
        if(this._pending.length) {
            enqueueMicrotask(()=>{
                const entries=this.takeRecords();
                if(entries.length) this._fn(entries,this);
            });
        }
    }
}
Object.assign(win,{DOMRect,DOMRectReadOnly,ResizeObserver,ResizeObserverEntry,
    IntersectionObserver,IntersectionObserverEntry,scroll:scrollTo,scrollTo,scrollBy});
