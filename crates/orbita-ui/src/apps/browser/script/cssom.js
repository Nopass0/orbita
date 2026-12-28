// Rule objects are local to one script realm. Only CSS text is handed to
// the bounded native parser. Link responses never enter this object graph.
const sheetNodes=new WeakMap(), ruleData=new WeakMap(), sheetLists=new WeakMap();
const collectionData=new WeakMap(), cssToken=Symbol();
const CSS_LIMIT=262144, RULE_LIMIT=2048;
const cssError=(name,message)=>new DOMException(message,name);
const cssQuota=()=>cssError("QuotaExceededError","Style sheet limit");
const cssSyntax=()=>cssError("SyntaxError","Expected one complete CSS rule");
const cssIndex=()=>cssError("IndexSizeError","Invalid rule index");

function constructed(sheet) {
    const data=sheets.get(sheet);
    return !!data && !data.owner;
}
function checkSize(n) {if(n>CSS_LIMIT) throw cssQuota();}

// Walk only structural tokens. A semicolon in content, url() or a quoted
// custom property cannot become a declaration or end the surrounding rule.
function cssPieces(source,rules=false,strict=false) {
    checkSize(source.length);
    const lexer=/\/\*[\s\S]*?\*\/|\/\*|"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*'|\\[\s\S]|[{}\[\]();'"]/g;
    const out=[], stack=[];
    let cursor=0,open=-1;
    function emit(end){
        const part=source.slice(cursor,end).trimEnd();
        let text=part.trimStart();
        if(rules) text=text.replace(/^(?:\s|\/\*[\s\S]*?\*\/)+/,"");
        if(text) {
            if(out.length>=RULE_LIMIT) throw cssQuota();
            if(rules) {
                if(open!==-1 || text.startsWith("@") && text.endsWith(";")) {
                    const edge=open<0?-1:open-(cursor+part.length-text.length);
                    const selector=edge<0?text:text.slice(0,edge).trim();
                    if(!selector) {if(strict) throw cssSyntax();}
                    else out.push([text,selector,edge]);
                } else if(strict) throw cssSyntax();
            } else out.push(text);
        }
        cursor=end;
        open=-1;
    }
    for(let match;(match=lexer.exec(source));) {
        const token=match[0];
        if(token==="/*" || token==="'" || token==='"') {
            if(strict) throw cssSyntax();
            break;
        }
        if(token.length!==1) continue;
        if(token==="(" || token==="[" || token==="{"){
            if(!stack.length && token==="{" && rules) open=match.index;
            if(stack.length>=64) throw cssQuota();
            stack.push(token==="("?")":token==="["?"]":"}");
        } else if(token===")" || token==="]" || token==="}") {
            if(stack.pop()!==token && strict) throw cssSyntax();
            if(rules && !stack.length && token==="}") emit(lexer.lastIndex);
        } else if(token===";" && !stack.length) {
            emit(match.index+(rules?1:0));
            cursor=lexer.lastIndex;
        }
    }
    if(stack.length && strict) throw cssSyntax();
    if(cursor<source.length) emit(source.length);
    return out;
}
class CSSCollection {
    constructor(token,getter){
        if(token!==cssToken) throw TypeError("Illegal constructor");
        const proxy=new Proxy(this,{
            get:(obj,key,receiver)=>{
                if(typeof key==="string" && /^(?:0|[1-9]\d*)$/.test(key))return getter()[+key];
                return Reflect.get(obj,key,receiver);
            },
            has:(obj,key)=>typeof key==="string" && /^(?:0|[1-9]\d*)$/.test(key)
                ? +key<getter().length:Reflect.has(obj,key),
            set:()=>false, deleteProperty:()=>false,defineProperty:()=>false
        });
        collectionData.set(proxy,getter);
        return proxy;
    }
    get length(){return collectionData.get(this)().length;}
    item(i){return collectionData.get(this)()[Number(i)>>>0]||null;}
    [Symbol.iterator](){return collectionData.get(this)()[Symbol.iterator]();}
}
class CSSRuleList extends CSSCollection {}
class StyleSheetList extends CSSCollection {}

const ruleTypes={
    STYLE_RULE:1,IMPORT_RULE:3,MEDIA_RULE:4,FONT_FACE_RULE:5,PAGE_RULE:6,
    KEYFRAMES_RULE:7,KEYFRAME_RULE:8,NAMESPACE_RULE:10,SUPPORTS_RULE:12
};
class CSSRule {
    constructor(token,sheet,text,selector,edge,type){
        if(token!==cssToken) throw TypeError("Illegal constructor");
        ruleData.set(this,{sheet,text,selector,edge,type});
    }
    get type(){return ruleData.get(this).type;}
    get parentStyleSheet(){return ruleData.get(this).sheet;}
    get parentRule(){return null;}
    get cssText(){return ruleData.get(this).text;}
}
Object.assign(CSSRule,ruleTypes);
Object.assign(CSSRule.prototype,ruleTypes);

function sheetChanged(sheet) {
    if(sheet.owner) {
        if(nodeDocument(sheet.owner)!==doc) return;
        // Editing a CSS rule does not mutate the style element's text.
        // A key-only reference would restore the previous native rules.
        if(handles instanceof InitialTree) handles.exposed.add(sheet.owner);
        if(!sheet.owner.isConnected) return;
    } else if(!renderedSheets?.has(sheet)) return;
    dirty=true;
}
function rewriteRule(data,selector,body) {
    const text=selector+" { "+body+" }";
    const parsed=cssPieces(text,true,true);
    if(parsed.length!==1 || parsed[0][1]!==selector || selector.startsWith("@")) throw cssSyntax();
    if(data.sheet){
        const sheet=syncSheet(data.sheet);
        if(data.sheet) {
            const size=sheet.size-data.text.length+text.length;
            checkSize(size);
            sheet.size=size;
            sheet.text=null;
            sheetChanged(sheet);
        }
    }
    data.text=text;
    data.selector=selector;
    data.edge=selector.length+1;
}
function declarationsOf(data){return data.text.slice(data.edge+1,-1).trim();}
class CSSStyleRule extends CSSRule {
    get selectorText(){return ruleData.get(this).selector;}
    set selectorText(value){
        const d=ruleData.get(this);
        try { rewriteRule(d,string(value).trim(),declarationsOf(d)); }
        catch(e){ if(e.name!=="SyntaxError") throw e; }
    }
    get style(){
        const d=ruleData.get(this);
        if(!d.style) {
            const owner={getAttribute:()=>declarationsOf(d),setAttribute:(_,body)=>rewriteRule(d,d.selector,body)};
            d.style=new Proxy(new CSSStyleDeclaration(owner),styleProxy);
        }
        return d.style;
    }
}
class CSSConditionRule extends CSSRule {
    get conditionText(){return ruleData.get(this).selector.replace(/^@\S+\s*/,"");}
}
class CSSMediaRule extends CSSConditionRule {}
class CSSSupportsRule extends CSSConditionRule {}
function makeRule(sheet,[text,name,edge],strict=false){
    if(!name.startsWith("@")) return new CSSStyleRule(cssToken,sheet,text,name,edge,1);
    const kind=name.match(/^@([\w-]+)/)?.[1].toLowerCase();
    if(strict && (kind==="import" || kind==="namespace"))
        throw cssError("HierarchyRequestError","Cannot add this external rule");
    const type=({__proto__:null,import:3,media:4,"font-face":5,page:6,keyframes:7,namespace:10,supports:12})[kind] || 0;
    const cls=type===4?CSSMediaRule:type===12?CSSSupportsRule:CSSRule;
    return new cls(cssToken,sheet,text,name,edge,type);
}
function resetSheet(d,text){
    checkSize(text.length);
    if(d.rules) for(const r of d.rules) ruleData.get(r).sheet=null;
    d.text=text;
    d.rules=null;
    d.size=text.length;
    sheetChanged(d);
}
function syncSheet(sheet){
    const d=sheets.get(sheet);
    if(!d)throw TypeError("Expected a style sheet");
    if(d.external) throw cssError("SecurityError","External CSS cannot be inspected");
    if(d.owner) {
        const text=d.owner.textContent;
        if(text!==d.original){
            resetSheet(d,text);
            d.original=text;
        }
    }
    return d;
}
function sheetRules(sheet) {
    const d=syncSheet(sheet);
    if(!d.rules) {
        d.rules=cssPieces(d.text,true).map(parts=>makeRule(sheet,parts));
        d.size=d.rules.reduce((n,r)=>n+ruleData.get(r).text.length+1,0);
    }
    return d.rules;
}
function cssTextFor(d) {
    return d.text??=d.rules.map(r=>ruleData.get(r).text).join("\n");
}
function sheetSource(owner) {
    if(owner.type && owner.type.toLowerCase()!=="text/css") return "";
    const sheet=sheetNodes.get(owner);
    return !sheet ? owner.textContent : cssTextFor(syncSheet(sheet));
}
class StyleSheet {
    constructor(token) { if(token!==cssToken)throw TypeError("Illegal constructor"); }
    get type(){return "text/css";}
    get href(){const d=sheets.get(this);return d.external?d.owner.href:null;}
    get ownerNode(){return sheets.get(this).owner;}
    get parentStyleSheet(){return null;}
    get title(){return this.ownerNode?.title||null;}
    get disabled(){const d=sheets.get(this);return d.owner?d.owner.disabled:d.disabled;}
    set disabled(value){
        const d=sheets.get(this);
        if(d.owner) d.owner.disabled=!!value;
        else if(d.disabled!==!!value){d.disabled=!!value;sheetChanged(d);}
    }
}
class CSSStyleSheet extends StyleSheet {
    constructor(options={}) {
        super(cssToken);
        const media=string(options?.media??"");
        checkSize(media.length);
        sheets.set(this,{media,owner:null,text:"",size:0,disabled:!!options?.disabled});
    }
    get ownerRule(){return null;}
    get cssRules(){
        const d=syncSheet(this);
        return d.list??=new CSSRuleList(cssToken,()=>sheetRules(this));
    }
    get rules(){return this.cssRules;}
    insertRule(rule,index=0){
        const rows=sheetRules(this), i=Number(index)>>>0;
        if(i>rows.length) throw cssIndex();
        if(rows.length>=RULE_LIMIT) throw cssQuota();
        const parsed=cssPieces(string(rule),true,true);
        if(parsed.length!==1) throw cssSyntax();
        const item=makeRule(this,parsed[0],true), d=sheets.get(this);
        const size=d.size+ruleData.get(item).text.length+1;
        checkSize(size);
        rows.splice(i,0,item);
        d.text=null;
        d.size=size;
        sheetChanged(d);
        return i;
    }
    deleteRule(index){
        const rows=sheetRules(this), i=Number(index)>>>0;
        if(i>=rows.length) throw cssIndex();
        const d=sheets.get(this), [item]=rows.splice(i,1);
        ruleData.get(item).sheet=null;
        d.size-=ruleData.get(item).text.length+1;
        d.text=null;
        sheetChanged(d);
    }
    replaceSync(value) {
        const d=sheets.get(this);
        if(d.owner) throw cssError("NotAllowedError","Expected a constructed sheet");
        const text=string(value);
        if(/@import\b/i.test(text)) throw cssError("NotAllowedError","Cannot import in a constructed sheet");
        if(d.text!==text) resetSheet(d,text);
    }
    async replace(value){this.replaceSync(value);return this;}
}
function nodeSheet(owner,external) {
    if(!owner.isConnected || (owner.type && owner.type.toLowerCase()!=="text/css") ||
        (external && (!owner.hasAttribute("href") || !words(owner.rel.toLowerCase()).includes("stylesheet"))))
        return null;
    let sheet=sheetNodes.get(owner);
    if(!sheet){
        sheet=new CSSStyleSheet();
        const text=external?"":owner.textContent;
        Object.assign(sheets.get(sheet),{owner,external,original:text,text,size:text.length});
        sheetNodes.set(owner,sheet);
    }
    return sheet;
}
class HTMLStyleElement extends Element {
    constructor(){super("style");}
    get sheet(){return nodeSheet(this,false);}
    get media(){return this.getAttribute("media")||"";}
    set media(value){this.setAttribute("media",value);}
}
class HTMLLinkElement extends Element {
    constructor(){super("link");}
    get sheet(){return nodeSheet(this,true);}
    get media(){return this.getAttribute("media")||"";}
    set media(value){this.setAttribute("media",value);}
}
for(const proto of [Document.prototype,ShadowRoot.prototype])
    Object.defineProperty(proto,"styleSheets",{configurable:true,get(){
        let list=sheetLists.get(this);
        if(!list) {
            list=new StyleSheetList(cssToken,()=>{
                const items=[];
                for(const n of descendants(this)) if(n instanceof HTMLStyleElement || n instanceof HTMLLinkElement) {
                    const sheet=n.sheet;
                    if(sheet) items.push(sheet);
                }
                return items;
            });
            sheetLists.set(this,list);
        }
        return list;
    }});
Object.assign(win,{StyleSheet,CSSStyleSheet,StyleSheetList,CSSRuleList,CSSRule,CSSStyleRule,
    CSSConditionRule,CSSMediaRule,CSSSupportsRule,HTMLStyleElement,HTMLLinkElement});
