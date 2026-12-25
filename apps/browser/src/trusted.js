// Per-realm Trusted Types. Keep the brand and the original payload private.
// The browser calls this before any author script. No policy can grant
// access to an origin that the network process would normally reject.
(() => {
  "use strict";
  const win=globalThis;
  const [required=false,canCompile=true,inlineHandlers=true]=win.__policy||[];
  delete win.__policy;
  const values=new WeakMap();
  const get=WeakMap.prototype.get.bind(values);
  const set=WeakMap.prototype.set.bind(values);
  const construct=Symbol("browser");
  class Branded {
    constructor(key,kind,value) {
      if(key!==construct)throw new TypeError("Illegal constructor");
      set(this,{kind,value});
      Object.freeze(this);
    }
    toString(){return get(this).value;}
    toJSON(){return get(this).value;}
  }
  class TrustedHTML extends Branded {}
  class TrustedScript extends Branded {}
  class TrustedScriptURL extends Branded {}
  const make=(kind,value)=>{
    const Ctor=kind==="TrustedHTML"?TrustedHTML:kind==="TrustedScript"?TrustedScript:TrustedScriptURL;
    return new Ctor(construct,kind,String(value));
  };
  const is=(kind,v)=>get(v)?.kind===kind;
  const policies=new WeakMap();
  let defaultPolicy=null, count=0;
  function convert(policy,kind,input,args) {
    const fn=policies.get(policy)["create"+kind.slice(7)];
    if(typeof fn!=="function")throw new TypeError("Missing "+kind+" policy callback");
    return fn(String(input),...args);
  }
  class TrustedTypePolicy {
    constructor(key,name,options){
      if(key!==construct)throw new TypeError("Illegal constructor");
      this.name=name;
      policies.set(this,{createHTML:options.createHTML,createScript:options.createScript,
        createScriptURL:options.createScriptURL});
      Object.freeze(this);
    }
    createHTML(value,...args){return make("TrustedHTML",convert(this,"TrustedHTML",value,args)??"");}
    createScript(value,...args){return make("TrustedScript",convert(this,"TrustedScript",value,args)??"");}
    createScriptURL(value,...args){return make("TrustedScriptURL",convert(this,"TrustedScriptURL",value,args)??"");}
  }
  function attributeType(tag,attribute) {
    tag=String(tag).toLowerCase();
    attribute=String(attribute).toLowerCase();
    if(attribute.startsWith("on"))return "TrustedScript";
    if(tag==="script" && ["src","href","xlink:href"].includes(attribute))return "TrustedScriptURL";
    if(tag==="iframe" && attribute==="srcdoc")return "TrustedHTML";
    return null;
  }
  class TrustedTypePolicyFactory {
    constructor(key){if(key!==construct)throw new TypeError("Illegal constructor");}
    createPolicy(name,options={}){
      name=String(name);
      if(name.length>256 || ++count>128 || (name==="default" && defaultPolicy))
        throw new TypeError("Invalid policy or duplicate default policy");
      const policy=new TrustedTypePolicy(construct,name,options);
      if(name==="default")defaultPolicy=policy;
      return policy;
    }
    isHTML(v){return is("TrustedHTML",v);}
    isScript(v){return is("TrustedScript",v);}
    isScriptURL(v){return is("TrustedScriptURL",v);}
    get defaultPolicy(){return defaultPolicy;}
    get emptyHTML(){return make("TrustedHTML","");}
    get emptyScript(){return make("TrustedScript","");}
    getAttributeType(tag,name){return attributeType(tag,name);}
    getPropertyType(tag,name){
      if(name==="innerHTML" || name==="outerHTML")return "TrustedHTML";
      if(String(tag).toLowerCase()==="script" && ["text","innerText","textContent"].includes(name))
        return "TrustedScript";
      return attributeType(tag,name);
    }
  }
  function check(kind,input,sink){
    if(!kind)return input;
    const held=get(input);
    if(held?.kind===kind)return held.value;
    if(!required)return input;
    if(defaultPolicy){
      const result=convert(defaultPolicy,kind,input,[kind,sink]);
      if(result!==null && result!==undefined)return String(result);
    }
    throw new TypeError(sink+" requires "+kind);
  }
  Object.assign(win,{TrustedHTML,TrustedScript,TrustedScriptURL,TrustedTypePolicy,
    TrustedTypePolicyFactory,trustedTypes:new TrustedTypePolicyFactory(construct)});
  win.__sinks={check,attributeType,inlineHandlers};
  // String compilation through eval or a Function constructor is disabled
  // when required by policy. The host's parser still evaluates approved tags.
  if(required || !canCompile) {
    const deny=()=>{throw new EvalError("String compilation disabled by document policy");};
    for(const original of [Function,(function*(){}).constructor,
        (async function(){}).constructor,(async function*(){}).constructor]){
      const proxy=new Proxy(original,{construct:deny,apply:deny});
      Object.defineProperty(original.prototype,"constructor",{value:proxy,writable:false,configurable:false});
      if(original===Function)Object.defineProperty(win,"Function",{value:proxy,writable:false,configurable:false});
    }
    Object.defineProperty(win,"eval",{value:deny,writable:false,configurable:false});
  }
})();
