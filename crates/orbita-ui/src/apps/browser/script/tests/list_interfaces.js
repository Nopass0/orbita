((group)=>{
    "use strict";
    const types=[
        ["lists","li","LI","value"],["lists","ol","OList","start"],
        ["lists","ul","UList","compact"],["lists","menu","Menu","compact"],
        ["pre","pre","Pre","width"],["pre","dir","Directory","compact"],
        ["collections","map","Map","areas"],["collections","datalist","DataList","options"],
        ["controls","label","Label","control"],["controls","legend","Legend","form"],
        ["controls","optgroup","OptGroup","label"]
    ];
    const fails=fn=>{try{fn();}catch(e){return e instanceof TypeError;}return false;};
    const owner=document.implementation.createHTMLDocument();
    const make=tag=>owner.createElement(tag), box=make("div");
    for(const [category,tag,key,member] of types) {
        if(group && group!==category) continue;
        const C=window["HTML"+key+"Element"];
        const proto=Object.create(C.prototype);
        if(Object.getPrototypeOf(proto)!==C.prototype || Object.getPrototypeOf(C.prototype)!==HTMLElement.prototype ||
            !fails(()=>new C()) || C.name!=="HTML"+key+"Element") return "constructor";
        const original=document.querySelector(tag), made=make(tag.toUpperCase());
        box.innerHTML="<"+tag+"></"+tag+">";
        for(const node of [original,original.cloneNode(true),made,box.firstChild,owner.importNode(original,true)]) {
            if(Object.getPrototypeOf(node)!==C.prototype || !(node instanceof C) ||
                Object.prototype.toString.call(node)!=="[object "+C.name+"]") return "element";
        }
        const getter=Object.getOwnPropertyDescriptor(C.prototype,member);
        if(!getter.enumerable || !getter.configurable || !fails(()=>getter.get.call(box)) ||
            !fails(()=>getter.get.call(proto)) || owner.createElementNS("urn:foreign",tag) instanceof C)
            return "brand";
        if(getter.set && !fails(()=>getter.set.call(box,1))) return "setter";
        window[C.name]=undefined;
        try {if(!(make(tag) instanceof C)) return "registry";}
        finally {window[C.name]=C;}
    }
    if(!group || group==="lists" || group==="pre") {
        for(const [tag,prop,fallback] of [["li","value",0],["ol","start",1],["pre","width",0]]) {
            const el=make(tag);
            if(el[prop]!==fallback) return "default";
            el.setAttribute(prop," \t-123x");
            if(el[prop]!==-123) return "parse";
            el.setAttribute(prop,"2147483648");
            if(el[prop]!==fallback) return "overflow";
            el[prop]=4294967293.5;
            if(el.getAttribute(prop)!=="-3" || !fails(()=>{el[prop]=Symbol();})) return "convert";
        }
        for(const [tag,key] of [["ol","reversed"],["ol","compact"],["ul","compact"],
            ["dir","compact"],["menu","compact"],["optgroup","disabled"]]) {
            const el=make(tag);
            el.setAttribute(key,"false");
            if(el[key]!==true) return "presence";
            el[key]=true;
            if(el.getAttribute(key)!=="") return "rewrite";
            el[key]=0;
            if(el.hasAttribute(key)) return "remove";
        }
    }
    if(!group || group==="collections") {
        for(const [tag,key,child] of [["map","areas","area"],["datalist","options","option"]]) {
            const node=make(tag), view=node[key], group=make("span"), a=make(child), b=make(child);
            if(view!==node[key] || !(view instanceof HTMLCollection) || view.length) return "identity";
            a.id="first"; b.name="second";
            group.append(b,owner.createElementNS("urn:other",child));
            node.append(a,group);
            if(view.length!==2 || view.namedItem("first")!==a || view.namedItem("second")!==b ||
                view[0]!==a || [...view][1]!==b) return "collection";
            a.remove();
            if(view.length!==1 || view.item(0)!==b || view.item(1)!==null) return "live";
            node.removeChild(group);
            if(view.length!==0) return "removed";
        }
    }
    if(!group || group==="controls") {
        const form=make("form"), host=make("section"), label=make("label"), hidden=make("input"),
            control=make("button"), group=make("optgroup"), field=make("fieldset"), legend=make("legend");
        hidden.type="hidden";
        label.append(hidden,control); field.append(legend); form.append(field,label); host.append(form);
        if(label.control!==control || label.form!==form || legend.form!==form) return "implicit";
        label.htmlFor="target";
        if(label.control || label.form) return "explicit";
        control.id="target";
        if(label.control!==control || label.getAttribute("for")!=="target") return "id";
        hidden.id="target";
        if(label.control) return "duplicate";
        hidden.remove();
        control.setAttribute("form","elsewhere");
        if(label.form) return "form-id";
        const other=make("form"); other.id="elsewhere"; host.append(other);
        if(label.form!==other) return "reassociate";
        label.remove();
        if(label.control!==control || label.form) return "detached";
        form.append(legend);
        if(legend.form) return "legend";
        group.textContent="text";
        if(group.label!=="") return "group";
        group.label="value";
        if(group.getAttribute("label")!=="value") return "label";
    }
    return "ok";
})
