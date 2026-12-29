// Mutation batches are delivered at a QuickJS microtask checkpoint, including
// mutations made by a callback. Registrations never cross document realms.
const mutationNodes = new WeakMap();
const mutationOwners = new WeakMap();
const pendingMutations = new Set();
const mutationJobs = new Set();
function deliverMutations() {
    const snapshot=Array.from(pendingMutations);
    pendingMutations.clear();
    for (const owner of snapshot) {
        const state=mutationOwners.get(owner);
        if (!state.records.length) continue;
        const records=state.records;
        state.records=[];
        safe(()=>state.fn.call(owner,records,owner),5);
    }
}
class MutationRecord {
    constructor(type,target,attr,old,added,removed,prev,next,namespace=null) {
        this.type=type;
        this.target=target;
        this.addedNodes=list(added?added.slice():[]);
        this.removedNodes=list(removed?removed.slice():[]);
        this.previousSibling=prev??null;
        this.nextSibling=next??null;
        this.attributeName=attr??null;
        this.attributeNamespace=namespace;
        this.oldValue=old??null;
    }
}
function mutation(type,target,attr,old,added,removed,prev,next,namespace=null) {
    if (!mutationJobs.size) return;
    let interested;
    for (let node=target;node;node=parentOf(node)) {
        const watches=mutationNodes.get(node);
        if (!watches) continue;
        for (const [owner,options] of watches) {
            if (!options[type] || (node!==target && !options.subtree)) continue;
            if (type==="attributes" && options.filter && (namespace!==null || !options.filter.has(attr))) continue;
            const capture=type==="attributes"?options.attrOld:type==="characterData" && options.textOld;
            interested ||= new Map();
            interested.set(owner,capture || interested.get(owner));
        }
    }
    if (!interested) return;
    const start=pendingMutations.size===0;
    for (const [owner,capture] of interested) {
        const state=mutationOwners.get(owner);
        if (state.records.length>=256) continue;
        state.records.push(new MutationRecord(type,target,attr,capture?old:null,added,removed,prev,next,namespace));
        pendingMutations.add(owner);
    }
    if (start && pendingMutations.size) enqueueMicrotask(deliverMutations);
}
class MutationObserver {
    constructor(fn) {
        if (typeof fn!=="function") throw TypeError("Expected a mutation callback");
        mutationOwners.set(this,{fn,records:[],targets:new Set()});
    }
    observe(target, options={}) {
        const state=mutationOwners.get(this);
        if (!(target instanceof Node)) throw TypeError("Expected a DOM node");
        const {subtree,childList,attributeFilter,attributeOldValue,characterDataOldValue}=options;
        const filter=attributeFilter===undefined?null:new Set(Array.from(attributeFilter,string));
        const attributes=options.attributes===undefined?!!filter || attributeOldValue!==undefined:!!options.attributes;
        const characterData=options.characterData===undefined?characterDataOldValue!==undefined:!!options.characterData;
        if ((!attributes && (filter || attributeOldValue)) || (!characterData && characterDataOldValue) ||
            !(attributes || characterData || childList)) throw TypeError("Invalid mutation options");
        if ((!mutationJobs.has(this) && mutationJobs.size>=96) ||
            (!state.targets.has(target) && state.targets.size>=128) || filter?.size>128)
            throw RangeError("Mutation observer limit");
        let watches=mutationNodes.get(target);
        if (!watches) mutationNodes.set(target,watches=new Map());
        watches.set(this,{subtree:!!subtree,childList:!!childList,attributes,characterData,
            filter,attrOld:!!attributeOldValue,textOld:!!characterDataOldValue});
        state.targets.add(target);
        mutationJobs.add(this);
    }
    disconnect() {
        const state=mutationOwners.get(this);
        for (const target of state.targets) mutationNodes.get(target)?.delete(this);
        state.targets.clear();
        state.records=[];
        mutationJobs.delete(this);
        pendingMutations.delete(this);
    }
    takeRecords() {
        const state=mutationOwners.get(this);
        const result=state.records;
        state.records=[];
        return result;
    }
}
Object.assign(win,{MutationObserver,MutationRecord});
