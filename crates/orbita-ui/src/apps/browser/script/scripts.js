
// A script parsed from innerHTML stays inert, even if moved or cloned.
// Only fresh HTML elements created by this realm are eligible. The native
// loader checks the resulting DOM node, URL, policy, MIME and integrity.
const freshScripts=new WeakSet();
const forcedAsync=new WeakSet();
class HTMLScriptElement extends Element {
    constructor(){super("script")}
    static supports(value){
        return value==="classic" || value==="module" || value==="importmap";
    }
    get text(){return this.textContent}
    set text(value){this.textContent=string(value)}
    get async(){return forcedAsync.has(this) || this.hasAttribute("async")}
    set async(value){forcedAsync.delete(this);this.toggleAttribute("async",!!value)}
}
for(const [name,attr] of [["noModule","nomodule"],["defer","defer"]])
    Object.defineProperty(HTMLScriptElement.prototype,name,{
        get(){return this.hasAttribute(attr)},set(v){this.toggleAttribute(attr,!!v)},configurable:true
    });
for(const key of ["charset","crossOrigin","integrity","nonce","referrerPolicy","fetchPriority"])
    Object.defineProperty(HTMLScriptElement.prototype,key,{
        get(){return this.getAttribute(key)??(key==="crossOrigin"?null:"")},
        set(v){if(v==null && key==="crossOrigin") this.removeAttribute(key);else this.setAttribute(key,v)},
        configurable:true
    });
win.HTMLScriptElement=HTMLScriptElement;
const preparedScripts=[];
function prepareScript(n) {
    if(!freshScripts.has(n) || preparedScripts.length===32 ||
        n.namespaceURI!=="http://www.w3.org/1999/xhtml" ||
        n.noModule || !n.hasAttribute("src") && !n.text.trim()) return;
    const type=n.type.split(";")[0].trim().toLowerCase();
    if(type && !["text/javascript","text/ecmascript","application/javascript","application/ecmascript","module"].includes(type))return;
    preparedScripts.push([n._key,n.async]);
    freshScripts.delete(n);
}
function scriptElement(tag) {
    const el=registered(tag);
    if(el instanceof HTMLScriptElement){
        freshScripts.add(el);
        forcedAsync.add(el);
    }
    return el;
}
// Script completion is called by the realm between JS_Eval and the
// microtask checkpoint. Module evaluation can itself return a promise
// waiting on top-level await or a pending fetch.
let activeScript=null,runningScript=null;
Object.defineProperty(Document.prototype,"currentScript",{
    get(){return this===doc?activeScript:null},configurable:true
});
function beginScript(key,module=false,external=false) {
    const el=handles.get(key);
    activeScript=!module && el instanceof HTMLScriptElement?el:null;
    runningScript={el,module,external};
}
function fireScript(el,loaded) {
    if(el instanceof HTMLScriptElement)
        el.dispatchEvent(new Event(loaded?"load":"error"));
}
function finishScript(failed,promise){
    const current=runningScript;
    activeScript=runningScript=null;
    if(!current || !current.external && !current.module) return;
    const {el,module}=current;
    if(failed && module) fireScript(el,false);
    else Promise.resolve(promise).then(()=>fireScript(el,true),()=>fireScript(el,false));
}
