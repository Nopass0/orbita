(()=>{
    const check=(ok,msg)=>{if(!ok) throw Error(msg)};
    function throws(name,action) {
        try { action(); } catch(e) { if(e.name===name) return; throw e; }
        throw Error("Expected "+name);
    }
    const c=document.createElement("canvas");
    c.width=16; c.height=12;
    const ctx=c.getContext("2d");
    const hit=(...args)=>ctx.isPointInPath(...args);
    const alpha=(x,y)=>ctx.getImageData(x,y,1,1).data[3];
    const p=new Path2D();
    check(p instanceof window.Path2D && Object.prototype.toString.call(p)==="[object Path2D]","brand");
    check(!hit(p,0,0) && !hit(1,1),"empty");
    p.moveTo(1,1); p.lineTo(7,1); p.lineTo(1,7);
    check(hit(p,2,2) && hit(p,4,4) && !hit(p,6,6) && !hit(p,NaN,2),"open triangle");
    p.closePath();
    const copy=new Path2D(p), joined=new Path2D();
    joined.addPath(copy,{a:2,d:0.5,m41:2,m42:7});
    check(hit(joined,6,8) && !hit(joined,2,2),"affine transform");
    joined.addPath(joined,{f:-7});
    check(hit(joined,6,1) && hit(joined,6,8),"self append");
    p.rect(10,1,2,2);
    copy.rect(12,2,2,2);
    check(!hit(copy,11,2) && !hit(p,13,3) && !hit(joined,13,3),"independent contours");
    joined.addPath(copy,{e:Infinity});
    check(!hit(joined,13,3),"nonfinite transform");
    throws("TypeError",()=>p.addPath({}));
    throws("TypeError",()=>p.addPath(copy,{a:2,m11:3}));
    throws("TypeError",()=>Path2D.prototype.moveTo.call({},0,0));
    throws("TypeError",()=>ctx.fill("unknown"));
    throws("IndexSizeError",()=>p.arc(0,0,-1,0,1));

    const rings=new Path2D("m1,1 8 0v8h-8z m2 2h4v4h-4z");
    check(hit(rings,4,4) && !hit(rings,4,4,"evenodd") && hit(rings,2,2,"evenodd"),"winding");
    const hole=new Path2D();
    hole.rect(1,1,8,8); hole.rect(7,3,-4,4);
    check(!hit(hole,4,4) && hit(hole,2,2),"opposite orientation");
    ctx.beginPath(); ctx.moveTo(10,1); ctx.lineTo(15,1); ctx.lineTo(10,6); ctx.closePath();
    ctx.globalAlpha=0.5;
    ctx.fill(rings,"evenodd");
    check(alpha(2,2)===128 && alpha(4,4)===0 && alpha(11,2)===0,"even odd pixels");
    ctx.fill();
    check(alpha(11,2)===128 && alpha(14,5)===0 && hit(11,2) && !hit(2,2),"current path");
    ctx.globalCompositeOperation="copy";
    ctx.fill(rings);
    check(alpha(2,2)===128 && alpha(4,4)===128 && alpha(11,2)===0 &&
          ctx.globalCompositeOperation==="copy","one composite for all contours");
    ctx.save(); ctx.beginPath(); ctx.rect(3,3,4,4); ctx.rect(4,4,2,2); ctx.restore();
    check(!hit(5,5,"evenodd") && hit(5,5) && !hit(11,2),"path independent of style stack");
    ctx.fill("evenodd");
    check(alpha(3,3)===128 && alpha(5,5)===0,"current path fill rule");
    c.width=c.width;
    check(!hit(5,5) && alpha(3,3)===0 && hit(rings,4,4),"resize invalidation");
    ctx.rect(1,1,5,5); ctx.reset();
    check(!hit(3,3),"reset");

    const curve=new Path2D();
    curve.moveTo(1,7); curve.bezierCurveTo(1,1,7,1,7,7);
    curve.moveTo(8,7); curve.quadraticCurveTo(11,-1,14,7);
    check(hit(curve,4,5) && hit(curve,11,5) && !hit(curve,4,1),"curves");
    ctx.beginPath(); ctx.arc(5,5,3,0,2*Math.PI); ctx.fill();
    check(hit(5,5) && !hit(2,2) && alpha(5,5)===255 && alpha(1,1)===0,"circle");
    ctx.beginPath(); ctx.ellipse(6,5,4,1,Math.PI/2,0,2*Math.PI);
    check(hit(6,2) && !hit(8,5),"rotated ellipse");
    const corner=new Path2D();
    corner.moveTo(1,1); corner.arcTo(7,1,7,7,3); corner.lineTo(7,7); corner.lineTo(1,7);
    check(hit(corner,4,2) && !hit(corner,6.8,1.2),"arcTo tangent");
    const svg=new Path2D("M1e0.5h6v6h-6z M9 5a3 3 0 016 0a3 3 0 01-6 0z");
    check(hit(svg,2,3) && hit(svg,12,5) && !hit(svg,9,2),"SVG numbers and arcs");
    check(hit(new Path2D("M1 5q2-6 4 0t4 0"),7,7) &&
          hit(new Path2D("M1 5c0-4 4-4 4 0s4 4 4 0"),7,7),"reflected controls");
    const prefix=new Path2D("M1 1L4 1 4 4 1 4Z ! M6 6h4v4z");
    check(hit(prefix,2,2) && !hit(prefix,8,7) && !hit(new Path2D("L1 1h5v5z"),2,2),"SVG syntax");
    return "ok";
})()
