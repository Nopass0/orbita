// Only origin-scoped strings cross this bridge. The native host chooses
// the namespace, validates each mutation and enforces the limits again.
const stores=[null,null], storeMaps=new WeakMap(), storeChanges=[];
let storeBytes=0;
function quota() {
    throw new DOMException("Web storage quota exceeded","QuotaExceededError");
}
const storeLength=win.__orbitaBytes;
delete win.__orbitaBytes;
function storedLength(s) {
    if(s.length>8192) quota();
    return storeLength(s);
}
function writeStorage(storage,key,value) {
    const area=storeMaps.get(storage), map=area.map;
    if (key===null) { if (!map.size) return; }
    else if (value===null ? !map.has(key) : map.get(key)===value) return;
    const k=key===null?0:storedLength(key), v=value===null?0:storedLength(value);
    if (k>256 || storeChanges.length>=64 || storeBytes+k+v>16384) quota();
    const previous=map.has(key)?k+storedLength(map.get(key)):0;
    const used=key===null?0:area.used-previous+(value===null?0:k+v);
    if (used>8192 || key!==null && !map.has(key) && map.size>=64) quota();
    if (key===null) map.clear();
    else if (value===null) map.delete(key);
    else map.set(key,value);
    area.used=used;
    storeBytes+=k+v;
    storeChanges.push([area.id,key,value]);
}
class Storage {
    constructor() { throw TypeError("Illegal constructor"); }
    get length() { return storeMaps.get(this).map.size; }
    key(index) {
        return Array.from(storeMaps.get(this).map.keys())[Number(index)>>>0]??null;
    }
    getItem(key) { return storeMaps.get(this).map.get(string(key))??null; }
    setItem(key,value) { writeStorage(this,string(key),string(value)); }
    removeItem(key) { writeStorage(this,string(key),null); }
    clear() { writeStorage(this,null,null); }
}
const namedStorage={
    get(t,k,s) {
        return typeof k!=="string" || k in t ? Reflect.get(t,k,s) : storeMaps.get(t).map.get(k);
    },
    has(t,k) { return k in t || storeMaps.get(t).map.has(k); },
    set(t,k,v) {
        if(typeof k!=="string") return false;
        writeStorage(t,k,string(v));
        return true;
    },
    deleteProperty(t,k) { if(typeof k==="string") writeStorage(t,k,null); return true; },
    ownKeys(t) { return Array.from(storeMaps.get(t).map.keys()); },
    getOwnPropertyDescriptor(t,k) {
        const values=storeMaps.get(t).map;
        if(values.has(k)) return {configurable:true,enumerable:true,writable:true,value:values.get(k)};
    }
};
class StorageEvent extends Event {
    constructor(name,init={}) {
        super(name,init);
        for (const k of ["key","oldValue","newValue","storageArea"]) this[k]=init[k]??null;
        this.url=init.url||"";
    }
    initStorageEvent(type,bubbles=false,cancelable=false,key=null,oldValue=null,newValue=null,
                     url="",storageArea=null) {
        if(!(this instanceof StorageEvent) || !arguments.length) throw TypeError("Expected storage event and type");
        if(storageArea!==null && !storeMaps.has(storageArea)) throw TypeError("Expected a storage area");
        if(eventRoutes.has(this)) return;
        const nullable=value=>value===null?null:string(value);
        const fields=[nullable(key),nullable(oldValue),nullable(newValue),string(url),storageArea];
        Event.prototype.initEvent.call(this,type,bubbles,cancelable);
        [this.key,this.oldValue,this.newValue,this.url,this.storageArea]=fields;
    }
}
function hydrateStorage(snapshot,notify=false) {
    for (let i=0;i<2;++i) {
        if(!snapshot) { stores[i]=null; continue; }
        const old=stores[i]?storeMaps.get(stores[i]).map:null;
        const map=new Map(snapshot[i]);
        let used=0;
        for (const [k,v] of map) used+=storedLength(k)+storedLength(v);
        const area={id:i,map,used};
        if(!stores[i]) {
            const target=Object.create(Storage.prototype);
            stores[i]=new Proxy(target,namedStorage);
            storeMaps.set(target,area);
            storeMaps.set(stores[i],area);
        } else {
            Object.assign(storeMaps.get(stores[i]),area);
        }
        if(!notify || !old) continue;
        const report=(key,oldValue,newValue)=>win.dispatchEvent(new StorageEvent("storage",{
            key,oldValue,newValue,url:snapshot[2],storageArea:stores[i]
        }));
        if(!map.size && old.size) report(null,null,null);
        else {
            for (const [k,v] of old) if(!map.has(k)) report(k,v,null);
            for (const [k,v] of Array.from(map)) if(old.get(k)!==v) report(k,old.get(k)??null,v);
        }
    }
}
Object.assign(win,{Storage,StorageEvent});
for(const [id,name] of ["localStorage","sessionStorage"].entries()) {
    Object.defineProperty(win,name,{enumerable:true,get() {
        if(!stores[id]) throw new DOMException("An opaque page has no storage","SecurityError");
        return stores[id];
    }});
}
