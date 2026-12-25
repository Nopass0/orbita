// Live traversal for template and component libraries. Never materialize
// the whole document for a single move or descend through rejected nodes.
(() => {
  "use strict";
  const ACCEPT=1, REJECT=2, SKIP=3;
  const NodeFilter=Object.freeze({
    FILTER_ACCEPT:ACCEPT,FILTER_REJECT:REJECT,FILTER_SKIP:SKIP,
    SHOW_ALL:0xffffffff,SHOW_ELEMENT:1,SHOW_ATTRIBUTE:2,SHOW_TEXT:4,
    SHOW_CDATA_SECTION:8,SHOW_ENTITY_REFERENCE:16,SHOW_ENTITY:32,
    SHOW_PROCESSING_INSTRUCTION:64,SHOW_COMMENT:128,SHOW_DOCUMENT:256,
    SHOW_DOCUMENT_TYPE:512,SHOW_DOCUMENT_FRAGMENT:1024,SHOW_NOTATION:2048
  });
  const token={}, filtering=new WeakSet(), current=new WeakMap();
  function move(walker){
    // At most 3500 nodes exist in a realm. Leave room for the ascent
    // when a callback moves the current subtree while it is inspected.
    let remaining=7200;
    return node=>{
      if(--remaining<0)throw new RangeError("document traversal budget");
      if(filtering.has(walker)){
        if(globalThis.DOMException)throw new DOMException("Recursive tree filter","InvalidStateError");
        throw Object.assign(new Error("Recursive tree filter"),{name:"InvalidStateError"});
      }
      if(!(walker.whatToShow & (1<<(node.nodeType-1))))return SKIP;
      const filter=walker.filter;
      if(!filter)return ACCEPT;
      filtering.add(walker);
      try{
        const status=Number(typeof filter==="function"?filter(node):filter.acceptNode(node));
        return status===ACCEPT?ACCEPT:status===REJECT?REJECT:SKIP;
      }finally{filtering.delete(walker);}
    };
  }
  function visible(walker,node) {
    if(node)current.set(walker,node);
    return node;
  }
  function child(parent,first,sibling,check) {
    let node=parent[first];
    while(node){
      const status=check(node);
      if(status===ACCEPT)return node;
      if(status===SKIP && node[first]){node=node[first];continue;}
      while(!node[sibling]){
        node=node.parentNode;
        if(!node || node===parent)return null;
      }
      node=node[sibling];
    }
    return null;
  }
  function adjacent(walker,first,sibling) {
    const check=move(walker);
    let node=walker.currentNode;
    while(node && node!==walker.root){
      if(node[sibling]){
        node=node[sibling];
        const status=check(node);
        if(status===ACCEPT)return visible(walker,node);
        if(status===SKIP){
          const nested=child(node,first,sibling,check);
          if(nested)return visible(walker,nested);
        }
      }else{
        node=node.parentNode;
        if(!node || node===walker.root || check(node)===ACCEPT)return null;
      }
    }
    return null;
  }
  class TreeWalker {
    constructor(key,root,whatToShow,filter) {
      if(key!==token || !(root instanceof Node))throw new TypeError("Expected a root node");
      if(filter!=null && typeof filter!=="function" && typeof filter!=="object")
        throw new TypeError("Expected a node filter");
      Object.defineProperties(this,{
        root:{value:root},whatToShow:{value:Number(whatToShow)>>>0},filter:{value:filter}
      });
      current.set(this,root);
    }
    get currentNode(){return current.get(this);}
    set currentNode(node){
      if(!(node instanceof Node))throw new TypeError("Expected a node");
      current.set(this,node);
    }
    parentNode() {
      const check=move(this);
      for(let node=this.currentNode;node && node!==this.root;){
        node=node.parentNode;
        if(node && check(node)===ACCEPT)return visible(this,node);
      }
      return null;
    }
    firstChild(){return visible(this,child(this.currentNode,"firstChild","nextSibling",move(this)));}
    lastChild(){return visible(this,child(this.currentNode,"lastChild","previousSibling",move(this)));}
    nextSibling(){return adjacent(this,"firstChild","nextSibling");}
    previousSibling(){return adjacent(this,"lastChild","previousSibling");}
    nextNode(){
      const check=move(this);
      let node=this.currentNode,status=ACCEPT;
      while(node){
        if(status!==REJECT && node.firstChild)node=node.firstChild;
        else{
          while(node && node!==this.root && !node.nextSibling)node=node.parentNode;
          if(!node || node===this.root)return null;
          node=node.nextSibling;
        }
        status=check(node);
        if(status===ACCEPT)return visible(this,node);
      }
      return null;
    }
    previousNode(){
      const check=move(this);
      let node=this.currentNode;
      while(node && node!==this.root){
        if(node.previousSibling){
          node=node.previousSibling;
          let status=check(node);
          while(status!==REJECT && node.lastChild){
            node=node.lastChild;
            status=check(node);
          }
          if(status===ACCEPT)return visible(this,node);
        }else{
          node=node.parentNode;
          if(node && check(node)===ACCEPT)return visible(this,node);
        }
      }
      return null;
    }
  }
  Document.prototype.createTreeWalker=function(root,whatToShow=NodeFilter.SHOW_ALL,filter=null){
    return new TreeWalker(token,root,whatToShow,filter);
  };
  Object.assign(globalThis,{TreeWalker,NodeFilter});
})();
