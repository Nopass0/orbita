// Synchronous, side-effect free helpers. The guest's Rust URL and CSS
// parsers serve both the page API and the browser, with identical inputs.
(() => {
  "use strict";
  const win=globalThis;
  const parse=win.__parseWeb;
  delete win.__parseWeb;
  const urlNames=["href","origin","protocol","username","password","host",
    "hostname","port","pathname","search","hash"];
  const urls=new WeakMap();
  function assign(url,op,base,value) {
    const result=parse(op+"\n"+base,String(value));
    if (result===null) {
      // Individual host, protocol and port setters ignore invalid components.
      if (op==="resolve" || op==="new" || op==="href") throw new TypeError("Invalid URL");
      return;
    }
    const parts=result.split("\n");
    let item=urls.get(url);
    if (!item) {
      const params=new URLSearchParams(parts[9]);
      urls.set(url,item={params});
      params._update=()=>assign(url,"search",url.href,params.toString());
    } else if (item.parts[9]!==parts[9]) {
      item.params._entries=new URLSearchParams(parts[9])._entries;
    }
    item.parts=parts;
  }
  class URL {
    constructor(input,base) {
      if (base===undefined) assign(this,"new","",input);
      else assign(this,"resolve",String(base),input);
    }
    static parse(input,base) {try{return new URL(input,base);}catch{return null;}}
    static canParse(input,base) {return URL.parse(input,base)!==null;}
    get searchParams(){return urls.get(this).params;}
    toString(){return this.href;}
    toJSON(){return this.href;}
  }
  urlNames.forEach((name,index)=>Object.defineProperty(URL.prototype,name,{
    configurable:true, enumerable:true,
    get(){return urls.get(this).parts[index];},
    set:name==="origin"?undefined:function(value){assign(this,name,this.href,value);}
  }));
  win.URL=URL;
  const fixedBase=!!win.__fixedBase;
  delete win.__fixedBase;
  Object.defineProperty(Node.prototype,"baseURI",{
    get() {
      const owner=this.ownerDocument || this;
      if(fixedBase) return owner.URL;
      const base=owner.querySelector("base[href]")?.getAttribute("href");
      return base ? URL.parse(base,owner.URL)?.href || owner.URL : owner.URL;
    }
  });
  for(const name of ["href","src","action","formAction","poster"]) {
    Object.defineProperty(Element.prototype,name,{
      configurable:true,
      get(){
        const value=this.getAttribute(name);
        if(value===null) return name==="action"?document.URL:"";
        return URL.parse(value,this.baseURI)?.href || value;
      },
      set(value){this.setAttribute(name,value);}
    });
  }

  let [width,height,dark,reduce]=win.__view || [1024,768,0,0];
  delete win.__view;
  const queries=new Set();
  const media=query=>parse("media\n"+[width,height,dark,reduce].join(","),query)==="1";
  class MediaQueryListEvent extends Event {
    constructor(type,init={}) {
      super(type,init);
      this.media=String(init.media||"");
      this.matches=!!init.matches;
    }
  }
  class MediaQueryList extends EventTarget {
    constructor(query){
      super();
      this.media=String(query);
      this._active=media(this.media);
    }
    get matches(){return media(this.media);}
    _listen(){
      if(queries.size<128 && !queries.has(this)){
        this._active=this.matches;
        queries.add(this);
      }
    }
    _prune(){
      if(!this.onchange && !this._events?.get("+change")?.size &&
          !this._events?.get("-change")?.size) queries.delete(this);
    }
    get onchange(){return this._handler||null;}
    set onchange(fn){this._handler=typeof fn==="function"?fn:null; if(this._handler)this._listen();else this._prune();}
    addEventListener(type,fn,opts) {
      super.addEventListener(type,fn,opts);
      if(type==="change" && fn) this._listen();
    }
    removeEventListener(type,fn,opts) {
      super.removeEventListener(type,fn,opts);
      this._prune();
    }
    addListener(fn){this.addEventListener("change",fn);}
    removeListener(fn){this.removeEventListener("change",fn);}
  }
  Object.assign(win,{MediaQueryList,MediaQueryListEvent,matchMedia:q=>new MediaQueryList(q)});
  const visualViewport=new EventTarget();
  Object.defineProperties(visualViewport,{
    width:{get:()=>width},height:{get:()=>height},scale:{value:1},offsetLeft:{value:0},offsetTop:{value:0}
  });
  Object.defineProperties(win,{
    innerWidth:{get:()=>width},innerHeight:{get:()=>height},devicePixelRatio:{value:1},
    visualViewport:{value:visualViewport}
  });
  Object.defineProperties(document.documentElement,{
    clientWidth:{get:()=>width},clientHeight:{get:()=>height}
  });
  win.__resize=(w,h,d,r)=>{
    const resized=width!==w || height!==h;
    [width,height,dark,reduce]=[w,h,d,r];
    if(resized) {
      win.dispatchEvent(new Event("resize"));
      visualViewport.dispatchEvent(new Event("resize"));
    }
    for(const q of [...queries]){
      const next=q.matches;
      if(next===q._active)continue;
      q._active=next;
      q.dispatchEvent(new MediaQueryListEvent("change",q));
    }
  };
})();
