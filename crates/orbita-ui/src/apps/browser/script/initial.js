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
        this.lazyChildren=new WeakSet();
        this.reordered=new WeakSet();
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
    get(key) {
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
                get(){return assign(tree.get(up));},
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
                    for(let k=key+1;k<=end;k=tree.end(k)+1) children.push(tree.get(k));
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
            stack.push([child || (this.missing[key]?this.get(key):key),parent]);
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
    modified(node) {
        if(super.get(node._key)!==node) return;
        if(this.index && node.nodeType===1 && node._key<=this.count) this.changed.add(node._key);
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
        if(target.isConnected) this.touch(target);
    }
    publish() {
        // A subtree which was absent from the last native document cannot
        // be referenced by its old key alone. Reattachment must transmit
        // it in full, even if no attributes were changed in the meantime.
        for(const n of this.removed) if(!n.isConnected)
            this.missing.fill(1,n._key,this.end(n._key)+1);
        this.removed.clear();
        this.paths.clear();
        this.exposed.clear();
    }
    // Undefined requests a normal DOM walk. Null is a definitive miss.
    // Preserve current DOM order by walking changed branches only.
    select(root,selector,out,id) {
        if(!this.initial(root)) return;
        let bucket, plan;
        if(id!==undefined) bucket="#"+id;
        else if(selector===":target") {
            const el=fragmentTarget();
            if(!el || el===root || !root.contains(el)) return null;
            if(out) out.push(el);
            return el;
        }
        else if(typeof selector!=="string") return;
        else if(/^[.#][\w-]+$/.test(selector)) bucket=selector;
        else if(/^[\w-]+$/.test(selector)) bucket=":"+selector.toLowerCase();
        else if(/^[\w-]+(?:[.#][\w-]+|\[[^\]]+\])+$/.test(selector)) {
            // A compound such as base[href] can search just the named tag.
            // The existing selector plan verifies all attributes/predicates.
            bucket=":"+/^[\w-]+/.exec(selector)[0].toLowerCase();
        }
        else {
            const attr=/^\[\s*([\w:-]+)\s*(?:[|*$^~]?=(?:"[^"]*"|'[^']*'|[^\s\]]+)\s*[iIsS]?)?\]$/.exec(selector);
            if(attr) bucket="["+attr[1].toLowerCase();
            else {
                plan=selectorPlan(selector);
                if(plan===noMatch) return null;
                bucket=selectorKeys.get(plan);
                if(!bucket) return;
            }
        }
        if(bucket.length>129) return;
        let keys=this.index[bucket] || [];
        if(this.changed.size)
            keys=Array.from(new Set([...keys,...this.changed])).sort((a,b)=>a-b);
        const test=id!==undefined?el=>el._attrs.get("id")===id:plan||selectorPlan(selector);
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
                let lo=0,hi=keys.length;
                while(lo<hi) {
                    const mid=(lo+hi)>>>1;
                    if(keys[mid]<=min) lo=mid+1;
                    else hi=mid;
                }
                for(let i=lo;i<keys.length && keys[i]<=max;i++) {
                    const element=this.get(keys[i]);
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
        return null;
    }
}
function finishPacked(count,head,body,index) {
    const tree=handles=new InitialTree(loading.parts,count,index);
    nextKey=count+1;
    doc.documentElement=tree.get(1);
    doc.childNodes.push(doc.documentElement);
    if(head) doc.head=tree.get(head);
    if(body) doc.body=tree.get(body);
    for(const name of Object.keys(index)) {
        if(name[0]!=="#") continue;
        const id=name.slice(1);
        if(!id || id in win) continue;
        const key=index[name][0];
        Object.defineProperty(win,id,{
            configurable:true,
            get(){return tree.get(key);},
            set(value){Object.defineProperty(win,id,{value,writable:true,configurable:true});}
        });
    }
    const args=loading.args;
    loading=null;
    finishInitial(...args);
    incremental=staged;
}
