// Indexed snapshots retain the matching *keys* in document order. A
// length check or a single item lookup must not allocate a wrapper for
// every unobserved sibling. Numeric properties are read-only like the
// indexed properties of NodeList. Iterators still use the same nodes.
function indexedNodes(tree,keys,offset,size) {
    const nodes=list([]);
    nodes.length=size;
    function contains(key) {
        if(typeof key!=="string" || !key.length || key.length>6) return false;
        const i=key>>>0;
        return i<size && String(i)===key;
    }
    function node(key) {
        const entry=keys[offset+(key>>>0)];
        return typeof entry==="number"?tree.node(entry):entry;
    }
    return new Proxy(nodes,{
        get(target,key,receiver) {
            return contains(key)?node(key):Reflect.get(target,key,receiver);
        },
        has(target,key) {return contains(key) || Reflect.has(target,key);},
        ownKeys(target) {
            const out=[];
            for(let i=0;i<size;i++) out.push(String(i));
            return out.concat(Reflect.ownKeys(target));
        },
        getOwnPropertyDescriptor(target,key) {
            if(contains(key)) return {get(){return node(key);},enumerable:true,configurable:true};
            return Reflect.getOwnPropertyDescriptor(target,key);
        },
        defineProperty(target,key,descriptor) {
            return key!=="length" && !contains(key) && Reflect.defineProperty(target,key,descriptor);
        },
        deleteProperty(target,key) {
            return !contains(key) && Reflect.deleteProperty(target,key);
        },
        preventExtensions() {return false;}
    });
}
function afterKey(keys,value) {
    let lo=0,hi=keys.length;
    while(lo<hi) {
        const mid=(lo+hi)>>>1;
        if(keys[mid]<=value) lo=mid+1;
        else hi=mid;
    }
    return lo;
}
// A selector list is indexable only when every alternative must match
// a known bucket. Merge in preorder and retain the full predicate for
// the final test. Fewer than 96 tokens can contribute to one lookup.
function mergeBuckets(index,buckets,disjoint=false) {
    const present=new Set();
    for(const name of buckets) {
        const keys=index[name];
        if(keys) present.add(keys);
    }
    if(!present.size) return [];
    if(present.size===1) return present.values().next().value;
    let count=0;
    for(const keys of present) count+=keys.length;
    const ordered=new Uint32Array(count);
    let offset=0;
    for(const keys of present) { ordered.set(keys,offset); offset+=keys.length; }
    ordered.sort();
    if(disjoint) return ordered;
    const out=[];
    let previous=0;
    for(let i=0;i<count;i++) {
        const k=ordered[i];
        if(k!==previous) {out.push(k); previous=k;}
    }
    return out;
}
// Initial HTML arrives as compact preorder intervals. Materialise a JS
// wrapper only when a page observes that node. Text, fields,
// listeners and JS identities then belong to that same instance forever.
class InitialTree extends Map {
    constructor(parts,count,index) {
        super();
        this.parts=parts;
        this.count=count;
        this.index=index;
        this.changed=new Set();
        this.attributes=new Set();
        this.lazyChildren=new WeakSet();
        this.reordered=new WeakSet();
        this.expanded=new WeakSet();
        this.removed=new Set();
        this.missing=new Uint8Array(count+1);
        this.exposed=new Set();
        this.paths=new Set();
        this.originalOrder=true;
        this.set(0,doc);
    }
    part(key) {
        let low=0,high=this.parts.length;
        while(high-low>1) {
            const mid=(high+low)>>>1;
            if(this.parts[mid][0]>key) high=mid;
            else low=mid;
        }
        return this.parts[low];
    }
    end(key) {
        if(!key) return this.count;
        const part=this.part(key);
        return part[3][(key-part[0])*4+3];
    }
    has(key) {
        return (key>=1 && key<=this.count && Number.isInteger(key)) || super.has(key);
    }
    // Host messages may name only rendered nodes. Light DOM selectors
    // and child lists still resolve hidden and unassigned descendants.
    get(key) {
        if(!key || this.visible?.[key]!==0) return this.node(key);
    }
    node(key) {
        const existing=super.get(key);
        if(existing || !Number.isInteger(key) || key<1 || key>this.count) return existing;
        const part=this.part(key), i=(key-part[0])*4, rows=part[3];
        const up=rows[i], parent=super.get(up), shape=part[1][rows[i+1]];
        const el=initialNode(key,parent,shape[0],shape[1],part[2][rows[i+2]],shape[2]);
        const tree=this;
        if(!parent) {
            // A reparenting operation may assign before the first read.
            // Always retire the lazy parent when writing the new one.
            function assign(value) {
                Object.defineProperty(el,"parentNode",{value,writable:true,configurable:true,enumerable:true});
                return value;
            }
            Object.defineProperty(el,"parentNode",{
                configurable:true,enumerable:true,
                get(){return assign(tree.node(up));},
                set:assign
            });
        }
        this.set(key,el);
        const end=rows[i+3];
        if(key<end) {
            this.lazyChildren.add(el);
            Object.defineProperty(el,"childNodes",{
                configurable:true,enumerable:true,
                get() {
                    tree.lazyChildren.delete(el);
                    const children=list([]);
                    Object.defineProperty(el,"childNodes",{
                        value:children,writable:true,configurable:true,enumerable:true
                    });
                    for(let k=key+1;k<=end;k=tree.end(k)+1) children.push(tree.node(k));
                    return children;
                }
            });
        }
        return el;
    }
    // A changed leaf can have thousands of unobserved siblings. Reuse
    // their keys without allocating wrappers or mutating the child list.
    pushInitial(stack,parent) {
        const start=stack.length;
        for(let key=parent+1,end=this.end(parent);key<=end;key=this.end(key)+1) {
            const child=super.get(key);
            const unknown=this.missing[key] || this.visible && this.visible[key]!==1;
            stack.push([child || (unknown?this.node(key):key),parent]);
        }
        for(let a=start,b=stack.length-1;a<b;++a,--b) {
            const swap=stack[a]; stack[a]=stack[b]; stack[b]=swap;
        }
    }
    initial(node) {
        return node===doc || !!(node && node._key>0 && node._key<=this.count && super.get(node._key)===node);
    }
    touch(node) {
        // Include the changed container and all its parents in the next
        // transaction. Untouched subtrees retain their stable native keys.
        for(let p=node;p && p!==doc && !this.paths.has(p);p=p.parentNode) this.paths.add(p);
    }
    modified(node,attribute) {
        if(super.get(node._key)!==node) return;
        if(this.index && node.nodeType===1 && node._key<=this.count) {
            this.changed.add(node._key);
            // Record which membership indexes may be stale. A style or aria
            // change should not revisit all nodes for a data-* query. Fall
            // back to conservative validation after 64 distinct attributes.
            if(this.attributes) {
                if(!attribute || attribute.length>128 || this.attributes.size>=64)
                    this.attributes=null;
                else this.attributes.add(attribute);
            }
        }
        this.exposed.add(node);
    }
    structure(target,added,removed) {
        // Keep preorder intervals on all *unmodified* branches. A single
        // removed or moved icon must not force subsequent ID lookups to
        // construct the entire document.
        for(let p=target;p && !this.reordered.has(p);p=p.parentNode) this.reordered.add(p);
        for(const n of removed) {
            if(this.initial(n)) {
                this.originalOrder=false;
                this.removed.add(n);
            }
        }
        if(nodeDocument(target)===doc && target.isConnected) this.touch(target);
    }
    // A copied range can be marked visible in one step only when its
    // original descendants are intact and it has never contained a host.
    expand(node) {
        for(let n=node;n && n!==doc && !this.expanded.has(n);n=n.parentNode)
            this.expanded.add(n);
    }
    reusable(node) {
        const key=node._key;
        if(!this.initial(node) || this.paths.has(node) || this.missing[key]) return false;
        return !hasPageShadow || !this.expanded.has(node) && (!this.visible || this.visible[key]===1);
    }
    beginProjection() {
        // Only untouched original intervals can be referenced. Dynamic
        // keys are always explicit and must disappear with their last slot.
        for(const key of this.dynamic || this.keys()) if(key>this.count) this.delete(key);
        this.dynamic=[];
        return new Uint8Array(this.count+1);
    }
    publish(visible) {
        this.visible=visible;
        // A subtree which was absent from the last native document cannot
        // be referenced by its old key alone. Reattachment must transmit
        // it in full, even if no attributes were changed in the meantime.
        for(const n of this.removed) if(nodeDocument(n)!==doc || !n.isConnected)
            this.missing.fill(1,n._key,this.end(n._key)+1);
        this.removed.clear();
        this.paths.clear();
        this.exposed.clear();
    }
    // Undefined requests a normal DOM walk. Null is a definitive miss.
    // Preserve current DOM order by walking changed branches only.
    select(root,selector,out,id) {
        if(!this.initial(root)) return;
        let bucket, plan, exact=false;
        if(id!==undefined) bucket="#"+id;
        else if(selector===":target") {
            const el=fragmentTarget();
            if(!el || el===root || !root.contains(el)) return null;
            if(!out) return el;
            out.push(el);
            return null;
        }
        else if(typeof selector!=="string") return;
        else if(/^[.#][\w-]+$/.test(selector)) {bucket=selector;exact=true;}
        else if(selector==="*" && out) {
            if(!this.elements) {
                const tags=Object.keys(this.index).filter(key=>key[0]===":");
                this.elements=mergeBuckets(this.index,tags,true);
            }
            exact=true;
            bucket="*";
        }
        else if(/^[\w-]+$/.test(selector)) {bucket=":"+selector.toLowerCase();exact=true;}
        else if(/^[\w-]+(?:[.#][\w-]+|\[[^\]]+\])+$/.test(selector)) {
            // A compound such as base[href] can search just the named tag.
            // The existing selector plan verifies all attributes/predicates.
            bucket=":"+/^[\w-]+/.exec(selector)[0].toLowerCase();
        }
        else {
            const attr=/^\[\s*([\w:-]+)\s*(?:[|*$^~]?=(?:"[^"]*"|'[^']*'|[^\s\]]+)\s*[iIsS]?)?\]$/.exec(selector);
            if(attr) {bucket="["+attr[1].toLowerCase();exact=!selector.includes("=");}
            else {
                plan=selectorPlan(selector);
                if(plan===noMatch) return null;
                bucket=selectorKeys.get(plan);
                if(!bucket) return;
            }
        }
        const group=typeof bucket!=="string";
        if(group && out) exact=selector.split(",").every(term=>/^(?:[.#]?[\w-]+|\[\s*[\w:-]+\s*\])$/.test(term.trim()));
        if(group?bucket.some(name=>name.length>129):bucket.length>129) return;
        let keys=group?mergeBuckets(this.index,bucket):
            bucket==="*"?this.elements:this.index[bucket] || [];
        // Tag membership cannot change on an attribute mutation. An
        // unchanged subtree remains a contiguous immutable key interval.
        const modified=this.changed.size && (group || bucket[0]!==":" && bucket!=="*" &&
            (!this.attributes || this.attributes.has(bucket[0]==="#"?"id":
                bucket[0]==="."?"class":bucket.slice(1))));
        const test=id!==undefined?el=>el._attrs.get("id")===id:plan||selectorPlan(selector);
        if(exact && out && modified && this.changed.size<=32) {
            // Sparse attribute edits only affect membership at those keys.
            // Copy before the first edit: earlier NodeLists keep the keys.
            let copied=false;
            for(const k of this.changed) {
                const at=afterKey(keys,k);
                const present=keys[at-1]===k;
                if(present===test(this.node(k))) continue;
                if(!copied) { keys=keys.slice(); copied=true; }
                if(present) keys.splice(at-1,1); else keys.splice(at,0,k);
            }
        } else if(modified) {
            exact=false;
            keys=Array.from(new Set([...keys,...this.changed])).sort((a,b)=>a-b);
        }
        if(exact && out && !this.reordered.has(root)) {
            const min=root===doc?0:root._key;
            const lo=afterKey(keys,min), hi=afterKey(keys,this.end(min));
            if(hi-lo>=32) return indexedNodes(this,keys,lo,hi-lo);
            for(let i=lo;i<hi;i++) out.push(this.node(keys[i]));
            return null;
        }
        const defer=exact && out && keys.length>=32;
        // A changed container already has its live child array. Walk just
        // these edges in order and jump over clean siblings in one step.
        const stack=[];
        let parent=root;
        for(;;) {
            if(this.reordered.has(parent) || !this.initial(parent)) {
                const children=parent.childNodes;
                for(let i=children.length-1;i>=0;--i)
                    if(children[i].nodeType===1) stack.push(children[i]);
            } else {
                const min=parent===doc?0:parent._key, max=this.end(min);
                const lo=afterKey(keys,min);
                for(let i=lo;i<keys.length && keys[i]<=max;i++) {
                    if(defer) {out.push(keys[i]);continue;}
                    const element=this.node(keys[i]);
                    if(!test(element)) continue;
                    if(!out) return element;
                    out.push(element);
                }
            }
            if(!stack.length) break;
            parent=stack.pop();
            if(test(parent)) {
                if(!out) return parent;
                out.push(parent);
            }
        }
        return defer?indexedNodes(this,out,0,out.length):null;
    }
}
function finishPacked(count,head,body,index) {
    const tree=handles=new InitialTree(loading.parts,count,index);
    nextKey=count+1;
    doc.childNodes.push(tree.node(1));
    for(const name of Object.keys(index)) if(name[0]==="#") exposeId(name.slice(1));
    const args=loading.args;
    loading=null;
    finishInitial(...args);
    incremental=staged;
}
