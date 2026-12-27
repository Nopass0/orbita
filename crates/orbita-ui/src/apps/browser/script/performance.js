// One timeline per realm. The clock already used by events, animation frames
// and video advances only on a browser turn. No resource timings are supplied
// by this document channel, including the actual start of the navigation.
const documentTimeline=(()=>{
    const token=Symbol(), phases=Object.create(null);
    const legacy=Object.freeze({type:0,redirectCount:0,TYPE_NAVIGATE:0,TYPE_RELOAD:1,
        TYPE_BACK_FORWARD:2,TYPE_RESERVED:255});
    const timing={navigationStart:0,unloadEventStart:0,unloadEventEnd:0,
        redirectStart:0,redirectEnd:0,fetchStart:0,domainLookupStart:0,domainLookupEnd:0,
        connectStart:0,secureConnectionStart:0,connectEnd:0,requestStart:0,
        responseStart:0,responseEnd:0};
    let origin=0, navigation;
    const entries=[];
    class PerformanceEntry {
        constructor(key,name,entryType,startTime,duration) {
            if(key!==token) throw TypeError("Illegal constructor");
            Object.assign(this,{name,entryType,startTime,duration});
        }
        toJSON() {return {...this};}
    }
    class PerformanceNavigationTiming extends PerformanceEntry {
        constructor(key,name) {
            // With no start timestamp we cannot infer a load duration from
            // the display clock. Leave the unavailable counters at zero.
            super(key,name,"navigation",0,0);
            this.type="navigate";
            this.redirectCount=this.workerStart=this.transferSize=this.encodedBodySize=this.decodedBodySize=0;
            for(const name of Object.keys(timing))
                if(name!=="navigationStart" && name!=="domLoading")
                    Object.defineProperty(this,name,{enumerable:true,get:()=>phases[name]??0});
            Object.freeze(this);
        }
    }
    for(const name of ["domLoading","domInteractive","domContentLoadedEventStart",
        "domContentLoadedEventEnd","domComplete","loadEventStart","loadEventEnd"]) {
        Object.defineProperty(timing,name,{enumerable:true,get(){
            return origin && phases[name]!==undefined ? origin+phases[name] : 0;
        }});
    }
    Object.freeze(timing);
    function timestamp(value) {
        const n=+value;
        if(!Number.isFinite(n) || n<0) throw TypeError("Invalid performance time");
        return n;
    }
    function resolve(value) {
        if(typeof value==="number") return timestamp(value);
        const name=`${value}`;
        if(Object.hasOwn(timing,name)) {
            if(phases[name]===undefined)
                throw new DOMException("Timing unavailable","InvalidAccessError");
            return phases[name];
        }
        for(let i=entries.length-1;i>=0;i--)
            if(entries[i].entryType==="mark" && entries[i].name===name) return entries[i].startTime;
        throw new DOMException("Unknown performance mark","SyntaxError");
    }
    class PerformanceMark extends PerformanceEntry {
        constructor(name,options) {
            if(!arguments.length) throw TypeError("Missing mark name");
            name=`${name}`;
            if(Object.hasOwn(timing,name)) throw new DOMException("Reserved mark name","SyntaxError");
            const start=options?.startTime;
            super(token,name,"mark",start===undefined?now:timestamp(start),0);
            this.detail=structuredClone(options?.detail??null);
            Object.freeze(this);
        }
    }
    class PerformanceMeasure extends PerformanceEntry {
        constructor(key,name,start,end,detail) {
            super(key,name,"measure",start,end-start);
            this.detail=structuredClone(detail??null);
            Object.freeze(this);
        }
    }
    function record(entry) {
        // Bound retained page data independently of the navigation entry.
        if(entries.length>=256) entries.shift();
        entries.push(entry);
        return entry;
    }
    function clear(type,name) {
        if(name!==undefined) name=`${name}`;
        for(let i=entries.length-1;i>=0;i--)
            if(entries[i].entryType===type && (name===undefined || entries[i].name===name))
                entries.splice(i,1);
    }
    function ordered() {
        const result=navigation?[navigation,...entries]:entries.slice();
        return result.sort((a,b)=>a.startTime-b.startTime);
    }
    class Performance extends EventTarget {
        constructor(key) {
            if(key!==token) throw TypeError("Illegal constructor");
            super();
        }
        now() {return now;}
        get timeOrigin() {return origin;}
        get timing() {return timing;}
        get navigation() {return legacy;}
        toJSON() {return {timeOrigin:origin,timing,navigation:legacy};}
        getEntries() {return ordered();}
        getEntriesByType(type) {
            if(!arguments.length) throw TypeError("Missing entry type");
            type=`${type}`;
            return ordered().filter(e=>e.entryType===type);
        }
        getEntriesByName(name,type) {
            if(!arguments.length) throw TypeError("Missing entry name");
            name=`${name}`;
            if(type!==undefined) type=`${type}`;
            return ordered().filter(e=>e.name===name && (type===undefined || e.entryType===type));
        }
        mark(name,options) {
            if(!arguments.length) throw TypeError("Missing mark name");
            return record(new PerformanceMark(name,options));
        }
        measure(name,start,end) {
            if(!arguments.length) throw TypeError("Missing measure name");
            name=`${name}`;
            let duration,detail;
            if(start && typeof start==="object") {
                const options=start;
                start=options.start;
                duration=options.duration;
                detail=options.detail;
                const finish=options.end;
                if((start!==undefined || finish!==undefined || duration!==undefined || detail!==undefined)
                    && (end!==undefined || start===undefined && finish===undefined ||
                        start!==undefined && finish!==undefined && duration!==undefined))
                    throw TypeError("Invalid measure options");
                if(finish!==undefined) end=finish;
            }
            let from=start===undefined?0:resolve(start), to=end===undefined?now:resolve(end);
            if(duration!==undefined) {
                if(end!==undefined) from=to-timestamp(duration);
                else to=timestamp(from+timestamp(duration));
            }
            return record(new PerformanceMeasure(token,name,from,to,detail));
        }
        clearMarks(name) {clear("mark",name);}
        clearMeasures(name) {clear("measure",name);}
    }
    Object.assign(win,{Performance,PerformanceEntry,PerformanceMark,PerformanceMeasure,
        PerformanceNavigationTiming,performance:new Performance(token)});
    return {
        begin() {
            const utc=Date.now();
            origin=utc>now?utc-now:0;
            phases.domLoading=now;
            navigation=new PerformanceNavigationTiming(token,win.location.href);
        },
        stamp(name) {phases[name]=now;}
    };
})();
