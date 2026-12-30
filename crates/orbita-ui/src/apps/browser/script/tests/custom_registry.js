(group=>{
    const byId=id=>document.getElementById(id);
    const define=(tag,Type)=>customElements.define(tag,Type);
    const el=name=>document.createElement(name);
    const events=[];
    if(!group || group==="names") {
        const first=byId("a"), last=byId("c");
        class Item extends HTMLElement {
            constructor() { super(); events.push(this.id); }
            connectedCallback() { events.push("+"+this.id); }
        }
        define("test-item",Item);
        if(events.join()!=="a,+a,b,+b,c,+c" || !(first instanceof Item) ||
           !(last instanceof Item) || last!==byId("c")) return "initial order";
        class Unused extends HTMLElement { constructor(){super();events.push("extra");} }
        define("test-unused",Unused);
        if(events.length!==6) return "duplicate reaction";
        // A period in a name must not mean a class selector.
        const dotted=el("test-a.b"), lookalike=el("test-a");
        lookalike.className="b";
        document.body.append(dotted,lookalike);
        class Dotted extends HTMLElement {}
        define("test-a.b",Dotted);
        if(!(dotted instanceof Dotted) || lookalike instanceof Dotted) return "literal";
    }
    if(!group || group==="changes") {
        const outer=byId("outer"), removed=byId("old");
        const root=outer.attachShadow({mode:"closed"}), shadow=el("test-child");
        shadow.id="shadow";
        root.append(shadow);
        // Populate the unresolved-name index before adding and moving nodes.
        define("test-empty",class extends HTMLElement {});
        removed.remove();
        const extra=el("test-child");
        extra.id="extra";
        document.body.insertBefore(extra,outer);
        const foreign=document.createElementNS("http://www.w3.org/2000/svg","test-child");
        document.body.append(foreign);
        class Child extends HTMLElement {
            constructor() { super(); events.push(this.id); }
        }
        define("test-child",Child);
        if(events.join()!=="extra,shadow,light" || !(shadow instanceof Child)
           || foreign instanceof Child || removed instanceof Child) return "shadow order";
        customElements.upgrade(removed);
        if(!(removed instanceof Child) || events.at(-1)!=="old") return "detached";
    }
    if(!group || group==="nested") {
        let nested=0;
        class Inner extends HTMLElement { constructor(){super();nested++;} }
        class Outer extends HTMLElement {
            connectedCallback() {
                const item=el("test-inner");
                this.append(item);
                define("test-inner",Inner);
            }
        }
        define("test-outer",Outer);
        if(nested!==2 || !(byId("inner") instanceof Inner)) return "reentrant";
    }
    if(group==="getters") {
        class Inner extends HTMLElement {}
        class Broken extends HTMLElement {
            static get observedAttributes() { define("test-inner",Inner); return []; }
            attributeChangedCallback() {}
        }
        try { define("test-broken",Broken); return "getter reentry"; }
        catch(e) { if(e.name!=="NotSupportedError") return "wrong getter error"; }
        if(customElements.getName(Broken) || customElements.get("test-inner")) return "leaked entry";
        define("test-inner",Inner);
        if(!(byId("inner") instanceof Inner)) return "registry locked";
    }
    if(group==="library") {
        for(let i=0;i<144;i++) define("lib-"+i,class extends HTMLElement {});
        class Last extends HTMLElement {}
        define("test-inner",Last);
        if(!(byId("inner") instanceof Last) || customElements.get("lib-0")===undefined)
            return "large registry";
    }
    return "ok";
})
