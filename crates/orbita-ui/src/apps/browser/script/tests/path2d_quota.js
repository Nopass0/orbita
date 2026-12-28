(()=>{
    const check=(ok,msg)=>{if(!ok) throw Error(msg)};
    function throws(name,action) {
        try { action(); } catch(e) { if(e.name===name) return; throw e; }
        throw Error("Expected "+name);
    }
    throws("QuotaExceededError",()=>new Path2D(" ".repeat(16385)));
    const many=new Path2D("M0 0h1v1h-1z");
    for(let i=0;i<9;i++) many.addPath(many);
    throws("QuotaExceededError",()=>many.addPath(many,{e:3}));
    // A partial append would leave no room for one more complete half.
    // The failed addition must leave the entire remaining capacity intact.
    const extra=new Path2D("M0 0h1v1h-1z");
    for(let i=0;i<8;i++) extra.addPath(extra);
    many.addPath(extra);
    throws("QuotaExceededError",()=>many.addPath(extra));
    return "ok";
})()
