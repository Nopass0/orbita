// Host-side conformance probes for Orbita's document realm. Production
// React tests are optional and use already installed packages, never a CDN.
import {readFileSync, existsSync} from "node:fs";
import {resolve, dirname} from "node:path";
import {fileURLToPath} from "node:url";
import {test} from "node:test";
import assert from "node:assert/strict";
import {createContext, runInContext} from "node:vm";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dom = readFileSync(resolve(root,"apps/browser/src/dom.js"),"utf8");
const web = readFileSync(resolve(root,"apps/browser/src/web.js"),"utf8");
const traversal = readFileSync(resolve(root,"apps/browser/src/traversal.js"),"utf8");
const messaging = readFileSync(resolve(root,"apps/browser/src/messaging.js"),"utf8");
function realm(html = "<!doctype html><html><head><title>Start</title></head><body><main id='root'></main></body></html>") {
  const context = createContext({__html:html,__url:"https://example.org/news?page=1#post"},
    {microtaskMode:"afterEvaluate"});
  const run = (s,filename="document.js") => {
    if (s==="__render()") {
      for(let step=0;step<98 && run("__runTask()");step++) {}
    }
    return runInContext(s,context,{filename,timeout:2000});
  };
  run(dom, "dom.js");
  run(traversal, "traversal.js");
  run(messaging, "messaging.js");
  return run;
}

test("inert HTML documents keep their own tree and cannot activate script resources",()=>{
  const run=realm();
  run(`
    let scripts=0,images=0;
    __installScriptLoader(()=>scripts++);
    __installImageLoader(()=>images++);
    const aux=document.implementation.createHTMLDocument("plain <em>title</em>");
    aux.body.innerHTML="<p>first</p>";
    const p=aux.body.firstChild;
    const tag=aux.createElement("script"), img=aux.createElement("img");
    tag.setAttribute("src","/no.js");
    img.setAttribute("src","/no.png");
    aux.body.append(tag,img);
  `);
  assert.equal(run("aux.title"),"plain <em>title</em>");
  assert.equal(run("aux instanceof HTMLDocument && aux.implementation instanceof DOMImplementation"),true);
  assert.equal(run("aux.doctype instanceof DocumentType && aux.doctype.name==='html'"),true);
  assert.equal(run("aux.defaultView===null && aux.location===null && p.ownerDocument===aux"),true);
  assert.equal(run("scripts+images"),0);
  assert.equal(run("document.importNode(p,true).firstChild.ownerDocument===document"),true);
  assert.equal(run("document.adoptNode(p)===p && p.firstChild.ownerDocument===document"),true);
  assert.equal(run("aux.querySelector('p')===null && !p.isConnected"),true);
  assert.equal(run("__render()"),"");
});

test("CharacterData splits and merges text without crossing comment boundaries",()=>{
  const run=realm();
  run(web,"web.js");
  run("const p=document.querySelector('main'), n=new Text('a🌐c'); p.append(n); const tail=n.splitText(3)");
  assert.equal(run("n.length"),3);
  assert.equal(run("n.wholeText"),"a🌐c");
  assert.equal(run("tail.data"),"c");
  assert.equal(run("n instanceof CharacterData && tail instanceof Text"),true);
  assert.throws(()=>run("tail.deleteData(-1,1)"),{name:"IndexSizeError"});
  assert.throws(()=>run("tail.append('x')"),{name:"HierarchyRequestError"});
  run("const note=new Comment('boundary');p.append(note,'d','e');p.normalize()");
  assert.equal(run("p.firstChild===n && tail.parentNode===null && n.nextSibling===note"),true);
  assert.equal(run("n.wholeText"),"a🌐c");
  assert.equal(run("p.textContent"),"a🌐cde");
  assert.equal(run("p.childNodes.length"),3);
  assert.equal(run("note.cloneNode() instanceof Comment"),true);
});

test("legacy events must initialize before dispatch and preserve modifiers and cancellation",()=>{
  const run=realm();
  run(web,"web.js");
  run("const target=document.getElementById('root'), event=document.createEvent('MouseEvents')");
  assert.throws(()=>run("target.dispatchEvent(event)"),/initialized/);
  run(`
    event.initMouseEvent("press",true,true,window,2,70,80,40,50,true,false,true,false,1,null);
    const calls=[];
    target.addEventListener("press",e=>{
      calls.push(e instanceof UIEvent,e instanceof MouseEvent,e.clientX,e.pageY,e.button,
        e.getModifierState("Control"),e.shiftKey,e.detail,e.eventPhase===Event.AT_TARGET);
      e.initEvent("blocked");
      e.returnValue=false;
    },{once:true});
  `);
  assert.equal(run("target.dispatchEvent(event)"),false);
  assert.equal(run("calls.join(',')"),"true,true,40,50,1,true,true,2,true");
  assert.equal(run("event.type"),"press");
  run("event.initEvent('change',false,false)");
  assert.equal(run("event.defaultPrevented || event.target!==null"),false);
  assert.equal(run("new WheelEvent('wheel',{deltaY:52}).deltaY"),52);
});

test("error reports include coordinates but never copy queries from stack frames",()=>{
  const run=realm();
  run(`
    let position;
    const problem=Object.assign(new Error("broken"),{stack:"   at demo (https://test.example/x?secret:27:13)"});
    onerror=(message,file,line,column)=>{position=[line,column].join(":");};
    __reportError(problem,"https://test.example/x?secret");
  `);
  assert.equal(run("position"),"27:13");
  const error=run("__readConsole()");
  assert.match(error,/broken.*:27:13/);
  assert.doesNotMatch(error,/secret/);
});

test("TreeWalker skips wrappers, prunes rejected subtrees and sees subsequent edits",()=>{
  const run=realm("<main><i>A</i><aside><b>hidden</b></aside><div><i>B</i><i>C</i></div><i>D</i></main>");
  run(`
    const root=document.querySelector("main"), F=NodeFilter;
    const w=document.createTreeWalker(root,F.SHOW_ELEMENT,{
      acceptNode(n){return n.localName==="aside"?F.FILTER_REJECT:
        n.localName==="div"?F.FILTER_SKIP:F.FILTER_ACCEPT;}
    });
  `);
  assert.equal(run("w.firstChild().textContent"),"A");
  assert.equal(run("w.nextSibling().textContent"),"B");
  assert.equal(run("w.nextNode().textContent"),"C");
  assert.equal(run("w.nextSibling().textContent"),"D");
  assert.equal(run("w.previousNode().textContent"),"C");
  assert.equal(run("w.previousSibling().textContent"),"B");
  assert.equal(run("w.previousSibling().textContent"),"A");
  assert.equal(run("w.parentNode()===root"),true);
  assert.equal(run("w.lastChild().textContent"),"D");
  assert.equal(run("w.nextNode()"),null);
  run("root.insertAdjacentHTML('beforeend','<b>E</b>')");
  assert.equal(run("w.nextNode().textContent"),"E");
  assert.equal(run("document.createTreeWalker(root,F.SHOW_TEXT).nextNode().data"),"A");
  assert.throws(()=>run("w.currentNode=null"),/Expected a node/);
  assert.throws(()=>run("const recursive=document.createTreeWalker(root,1,()=>recursive.nextNode());recursive.nextNode()"),/Recursive tree filter/);
  assert.equal(run("w.currentNode.textContent"),"E");
});

test("unchanged pages, location and no native bridge",()=>{
  const run=realm();
  assert.equal(run("document.title"),"Start");
  assert.equal(run("location.hostname"),"example.org");
  assert.equal(run("document.baseURI"),"https://example.org/news?page=1#post");
  assert.equal(run("typeof process + typeof require + typeof fetch"),"undefinedundefinedundefined");
  run("const detached=document.createElement('div');detached.innerHTML='<b>inert</b>';detached.id='probe';");
  assert.equal(run("__render()"),"");
  assert.equal(run("__render()"),"");
});

test("selectors, mutation, attributes, escaping and document.write",()=>{
  const run=realm("<div id='a'><p>x &amp; y</p><p class='extra' data-key='123'>z</p></div>");
  run(String.raw`
    document.title = "А < Б";
    const first = document.querySelector("#a > p:first-child");
    first.classList.add("item");
    first.setAttribute("title", '"quoted"');
    first.dataset.note = "a > b";
    first.append(" & two");
    const e = document.createElement("a");
    e.href = "/search?q=test&next=1";
    e.textContent = "link";
    document.querySelector('div p.extra[data-key="123"]').replaceWith(e);
    document.getElementById("a").insertAdjacentHTML("beforeend", "<b><em>да</em></b>");
    document.write("<p>after</p>");
  `);
  assert.equal(run("document.querySelectorAll('#a > p.item, #a em').length"),2);
  const html=run("__render()");
  assert.match(html,/<title>А &lt; Б<\/title>/);
  assert.match(html,/title="&quot;quoted&quot;" data-note="a &gt; b"/);
  assert.match(html,/x &amp; y &amp; two/);
  assert.match(html,/<a href="\/search\?q=test&amp;next=1">link<\/a>/);
  assert.match(html,/<b><em>да<\/em><\/b><\/div><p>after<\/p>/);
  assert.equal(run("__render()"),"");
});

test("lifecycle, scripts, microtasks, bounded timers and cancellation",()=>{
  const run=realm("<div id='root'></div><script>load('<b>inert</b>')</script><noscript>fallback</noscript>");
  run(String.raw`
    const root=document.getElementById("root");
    const add=x=>root.append(x);
    queueMicrotask(()=>add("a"));
    document.addEventListener("DOMContentLoaded",()=>add("b"));
    window.onload=()=>{add("c"); setTimeout(add,1,"d");};
    requestAnimationFrame(()=>add("f"));
    clearTimeout(setTimeout(add,0,"bad"));
    setTimeout(add,1200,"late");
    setInterval(add,100,"!");
  `);
  const result=run("__render()");
  assert.match(result,/abcdf!!!!/);
  assert.doesNotMatch(result,/inert|fallback|bad|late/);
  assert.equal(run("__render()"),"");
  assert.equal(run("document.readyState"),"complete");
});

test("replacing children, fragments, template text and inline visibility",()=>{
  const run=realm();
  run(String.raw`
    const root=document.getElementById("root");
    root.innerHTML="<div><b>discard</b></div><input name='x' disabled>";
    const f=document.createDocumentFragment();
    f.append(document.createElement("small"),document.createTextNode("<b>escaped</b>"));
    root.firstChild.replaceChildren(f);
    root.lastChild.style.display="none";
    const stylesheet=document.createElement("style");
    stylesheet.textContent="input { display: block !important }";
    document.head.appendChild(stylesheet);
    const u=document.createElement("span");
    u.innerText="done";
    root.appendChild(u);
  `);
  assert.equal(run("f.childNodes.length"),0);
  assert.equal(run("root.children.length"),3);
  assert.throws(()=>run("root.appendChild(root)"));
  const html=run("__render()");
  assert.match(html,/<style>input { display: block !important }<\/style>/);
  assert.match(html,/<div><small><\/small>&lt;b&gt;escaped&lt;\/b&gt;<\/div><input [^>]*style="display: none"><span>done<\/span>/);
});

test("message ports retain FIFO order and drain Promise jobs between deliveries",()=>{
  const run=realm();
  run(`
    const {port1,port2}=new MessageChannel();
    const root=document.getElementById("root");
    port1.onmessage=e=>{
      root.append(e.data.name);
      Promise.resolve().then(()=>root.append("+"));
    };
    const payload={name:"alpha"};
    port2.postMessage(payload);
    payload.name="beta";
    port2.postMessage(payload);
    root.append("ready ");
  `);
  assert.match(run("__render()"),/ready alpha\+beta\+/);
  run("port1.close(); port2.postMessage(null)");
  assert.equal(run("__render()"),"");
});

test("document limits bound repeated creation and self-scheduling",()=>{
  const run=realm();
  assert.throws(()=>run("for(let i=0;i<5000;i++)document.createElement('p')"), /document budget/);
  const timer=realm();
  timer("let calls=0; function again(){calls++;queueMicrotask(again)}; again();");
  timer("__render()");
  assert.ok(timer("calls")<=97);
});

function mount(run) {
  run(String.raw`
    function Demo() {
      const [label,setLabel]=React.useState("initial");
      React.useEffect(()=>{setLabel("updated")},[]);
      return React.createElement("article",{className:"test"},
        React.createElement("h1",null,"Hello from React"),
        React.createElement("a",{href:"/next"},label));
    }
    const mount=ReactDOM.createRoot(document.getElementById("root"));
    mount.render(React.createElement(Demo));
  `);
  const result=run("__render()");
  assert.equal(run("globalThis.__lastError"),undefined);
  assert.match(result,/<article class="test"><h1>Hello from React<\/h1><a href="\/next">updated<\/a><\/article>/);
  run("mount.unmount()");
  assert.doesNotMatch(run("__render()"),/Hello from React/);
}

const umd = resolve(process.env.ORBITA_REACT_UMD || resolve(root,"target/react-check/node_modules"));
const scripts = ["react/umd/react.production.min.js","react-dom/umd/react-dom.production.min.js"];
test("production ReactDOM UMD mounts real hooks and unmounts",{
  skip:!scripts.every(file=>existsSync(resolve(umd,file))) && !process.env.ORBITA_REACT_UMD
},()=>{
  const run=realm();
  for(const file of scripts) run(readFileSync(resolve(umd,file),"utf8"),file);
  mount(run);
});

const cjs=resolve(process.env.ORBITA_REACT_CJS || resolve(root,"target/browser-js/node_modules"));
const modules={
  react:"react/cjs/react.production.js",
  scheduler:"scheduler/cjs/scheduler.production.js",
  "react-dom":"react-dom/cjs/react-dom.production.js",
  client:"react-dom/cjs/react-dom-client.production.js"
};
test("production React DOM client CJS mounts real hooks and unmounts",{
  skip: !Object.values(modules).every(file=>existsSync(resolve(cjs,file))) && !process.env.ORBITA_REACT_CJS
},()=>{
  const run=realm();
  run("const packages=Object.create(null); const require=name=>packages[name];");
  for (const [key,file] of Object.entries(modules)) {
    const js=readFileSync(resolve(cjs,file),"utf8");
    run("(function(exports){"+js+"\n})(packages["+JSON.stringify(key)+"]={});",file);
  }
  run("const React=packages.react, ReactDOM=packages.client;");
  mount(run);
});
