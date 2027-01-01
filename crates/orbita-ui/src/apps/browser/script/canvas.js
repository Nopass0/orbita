// The SDK reader and the compositor use the same origin-clean canvas API.
// The linked browser sends bounded RGBA bytes, never base64 or a URL, for
// ordinary paints. Only explicit toDataURL calls request PNG conversion.
const nativeCanvas=win.__orbitaCanvas;
const canvasChanges=new Set();
function queueCanvas(node) {
    if(canvasChanges.size<8 && nodeDocument(node)===doc && node.isConnected) canvasChanges.add(node);
}
const canvasAPI=win.__installCanvas(Element,queueCanvas,
    (name,message)=>new DOMException(message,name),
    (op,color)=>op==="color\n"?nativeCanvas(-1,0,0,color):null,
    (width,height,pixels)=>nativeCanvas(0,width,height,pixels));
const CanvasElement=win.HTMLCanvasElement;
delete win.__installCanvas;
delete win.__orbitaCanvas;
function publishCanvases() {
    for(const canvas of canvasChanges) {
        if(!canvas.isConnected || canvas._key<=0 || handles.get(canvas._key)!==canvas) continue;
        const pixels=canvasAPI.pixels(canvas);
        if(pixels && pixels.length) nativeCanvas(canvas._key,canvas.width,canvas.height,pixels);
    }
    canvasChanges.clear();
}

// Paths belong to this document. Keep flattened subpaths in private arrays,
// never a chain of references to other paths, even for p.addPath(p).
(() => {
    const paths=new WeakMap(), current=new WeakMap();
    const proto=win.CanvasRenderingContext2D.prototype;
    const canvasOf=Object.getOwnPropertyDescriptor(proto,"canvas").get;
    const {fillRect,clearRect,getImageData,createImageData,putImageData}=proto;
    const turn=2*Math.PI;
    function quota() { throw new DOMException("Canvas path limit","QuotaExceededError"); }
    function radius(r) {
        if(r<0) throw new DOMException("Negative radius","IndexSizeError");
    }
    // Subpath lengths stay valid when copied to a different offset.
    // Lengths and offsets are measured in coordinates (two per point).
    class Outline {
        constructor(copy) {
            this.length=copy?copy.length:0;
            this.count=copy?copy.count:0;
            this.xy=copy?copy.xy.slice(0,this.length):new Float64Array(0);
            this.spans=copy?copy.spans.slice(0,this.count):new Uint16Array(0);
        }
        get x() { return this.xy[this.length-2]??0; }
        get y() { return this.xy[this.length-1]??0; }
        reserve(n) {
            const used=this.length/2, want=used+n;
            if(want>4096) quota();
            // At most one subpath per point, including singleton moves.
            if(want*2<=this.xy.length && this.count+n<=this.spans.length) return;
            const capacity=Math.min(4096,Math.max(8,want,used*2));
            const xy=new Float64Array(capacity*2), spans=new Uint16Array(capacity);
            xy.set(this.xy.subarray(0,this.length));
            spans.set(this.spans.subarray(0,this.count));
            this.xy=xy; this.spans=spans;
        }
        point(x,y,move=false) {
            if(!Number.isFinite(x) || !Number.isFinite(y)) return;
            // Curves reserve their entire span up front. Only a new
            // contour can need another span when coordinate space remains.
            const first=move || !this.length;
            if(this.length===this.xy.length || (first && this.count===this.spans.length))
                this.reserve(1);
            if(first) this.spans[this.count++]=0;
            this.spans[this.count-1]+=2;
            this.xy[this.length++]=x; this.xy[this.length++]=y;
        }
        close() {
            if(!this.count) return;
            const i=this.length-this.spans[this.count-1];
            // Filling and hit testing implicitly close every subpath.
            // Drawing after closePath starts again at the initial point.
            if(i+2<this.length) this.point(this.xy[i],this.xy[i+1],true);
        }
        edges(visit,scanY) {
            const xy=this.xy;
            for(let first=0,s=0;s<this.count;s++) {
                const end=first+this.spans[s];
                if(end-first>2) {
                    for(let i=first,j=end-2;i<end;j=i,i+=2) {
                        const ay=xy[j+1], by=xy[i+1];
                        // Keep both vertices on the query row. Horizontal
                        // borders are hits too. Fills need every edge.
                        if(scanY!==undefined && ((ay<scanY && by<scanY) || (ay>scanY && by>scanY)))
                            continue;
                        if(visit(xy[j],ay,xy[i],by)) return true;
                    }
                }
                first=end;
            }
            return false;
        }
    }
    function path(value) {
        const p=paths.get(value);
        if(!p) throw new TypeError("Expected Path2D");
        return p;
    }
    // Resizing (even to the same size) and reset() both replace the pixel
    // buffer. save()/restore() leave the current path alone.
    function drawing(ctx) {
        const key=canvasAPI.pixels(canvasOf.call(ctx)) || ctx;
        if(!current.has(key)) current.set(key,new Outline());
        return current.get(key);
    }
    function matrix(t) {
        if(t!=null && typeof t!=="object" && typeof t!=="function")
            throw new TypeError("Expected a 2D transform");
        function entry(name,alias,fallback=0) {
            const a=t?.[name], b=t?.[alias];
            if(a===undefined) return b===undefined?fallback:+b;
            const n=+a;
            if(b!==undefined && !Object.is(n,+b)) throw new TypeError("Conflicting matrix entries");
            return n;
        }
        return [entry("a","m11",1),entry("b","m12"),entry("c","m21"),
                entry("d","m22",1),entry("e","m41"),entry("f","m42")];
    }
    class Path2D {
        constructor(source="") {
            const copy=paths.get(source), p=new Outline(copy);
            if(!copy && source!=="") readSVG(p,String(source));
            paths.set(this,p);
        }
        addPath(source,transform=undefined) {
            const target=path(this), other=path(source), values=matrix(transform);
            if(!values.every(Number.isFinite)) return;
            const [a,b,c,d,e,f]=values, offset=target.length;
            const n=other.length, count=other.count;
            if(!n) return;
            target.reserve(n/2);
            // Write only beyond the visible prefix until all transformed
            // points are finite. No partial path survives a failed append.
            if(a===1 && b===0 && c===0 && d===1 && e===0 && f===0) {
                target.xy.set(other.xy.subarray(0,n),offset);
            } else {
                for(let i=0;i<n;i+=2) {
                    const x=other.xy[i], y=other.xy[i+1];
                    const u=a*x+c*y+e, v=b*x+d*y+f;
                    if(!Number.isFinite(u) || !Number.isFinite(v)) return;
                    target.xy[offset+i]=u; target.xy[offset+i+1]=v;
                }
            }
            target.spans.set(other.spans.subarray(0,count),target.count);
            target.count+=count; target.length+=n;
        }
        get [Symbol.toStringTag]() { return "Path2D"; }
    }
    Object.defineProperty(win,"Path2D",{value:Path2D,writable:true,configurable:true});

    // Flatten at construction, with fixed upper bounds even for enormous
    // radii and angles. No recursion or iteration over unwrapped turns.
    function cubic(p,x1,y1,x2,y2,x,y) {
        const x0=p.length?p.x:x1, y0=p.length?p.y:y1;
        const bend=Math.max(Math.abs(x0-2*x1+x2),Math.abs(y0-2*y1+y2),
                            Math.abs(x1-2*x2+x),Math.abs(y1-2*y2+y));
        const steps=Math.min(64,Math.max(4,Math.ceil(Math.sqrt(6*bend))));
        p.reserve(steps+(p.length?0:1));
        if(!p.length) p.point(x0,y0);
        for(let i=1;i<steps;i++) {
            const t=i/steps, u=1-t, a=u*u*u, b=3*t*u*u, c=3*u*t*t, d=t*t*t;
            p.point(a*x0+b*x1+c*x2+d*x,a*y0+b*y1+c*y2+d*y);
        }
        p.point(x,y);
    }
    function quadratic(p,cx,cy,x,y) {
        const x0=p.length?p.x:cx, y0=p.length?p.y:cy;
        cubic(p,(x0+2*cx)/3,(y0+2*cy)/3,(x+2*cx)/3,(y+2*cy)/3,x,y);
    }
    function ellipse(p,x,y,rx,ry,angle,start,end,ccw,connect=true) {
        radius(rx); radius(ry);
        const delta=end-start, cos=Math.cos(angle), sin=Math.sin(angle);
        let sweep=delta%turn;
        if(!ccw && delta>=turn) sweep=turn;
        else if(ccw && delta<=-turn) sweep=-turn;
        else if(ccw && sweep>0) sweep-=turn;
        else if(!ccw && sweep<0) sweep+=turn;
        const quarter=Math.min(32,Math.max(4,Math.ceil(1.6*Math.sqrt(Math.max(rx,ry)))));
        const steps=Math.ceil(4*quarter*(Math.abs(sweep)/turn));
        p.reserve(steps+(connect?1:0));
        start%=turn;
        for(let i=connect?0:1;i<=steps;i++) {
            const t=start+(i?sweep*i/steps:0), u=rx*Math.cos(t), v=ry*Math.sin(t);
            p.point(x+cos*u-sin*v,y+sin*u+cos*v);
        }
    }
    function tangent(p,x1,y1,x2,y2,r) {
        radius(r);
        const ax=p.x-x1, ay=p.y-y1, bx=x2-x1, by=y2-y1;
        const a=Math.hypot(ax,ay), b=Math.hypot(bx,by);
        if(!p.length || !r || !a || !b) return p.point(x1,y1);
        const ux=ax/a, uy=ay/a, vx=bx/b, vy=by/b, cross=ux*vy-uy*vx;
        if(Math.abs(cross)<1e-12) return p.point(x1,y1);
        const scale=r/Math.abs(cross), dist=scale*(1+ux*vx+uy*vy);
        const cx=(ux+vx)*scale, cy=(uy+vy)*scale;
        ellipse(p,x1+cx,y1+cy,r,r,0,Math.atan2(uy*dist-cy,ux*dist-cx),
                Math.atan2(vy*dist-cy,vx*dist-cx),cross>0);
    }
    const commands={
        closePath(p) { p.close(); },
        moveTo(p,x,y) { p.point(x,y,true); },
        lineTo(p,x,y) { p.point(x,y); },
        rect(p,x,y,w,h) {
            p.reserve(5);
            p.point(x,y,true); p.point(x+w,y); p.point(x+w,y+h); p.point(x,y+h); p.close();
        },
        quadraticCurveTo:quadratic, bezierCurveTo:cubic, arcTo:tangent,
        arc(p,x,y,r,start,end,ccw=false) { ellipse(p,x,y,r,r,0,start,end,ccw); },
        ellipse(p,x,y,rx,ry,angle,start,end,ccw=false) { ellipse(p,x,y,rx,ry,angle,start,end,ccw); }
    };
    for(const [name,command] of Object.entries(commands)) {
        const count=command.length-1;
        for(const [owner,lookup] of [[Path2D.prototype,path],[proto,drawing]]) {
            const method=function() {
                const p=lookup(this);
                if(arguments.length<count) throw new TypeError("Missing path coordinates");
                const args=[];
                for(let i=0;i<count;i++) args.push(+arguments[i]);
                if(args.every(Number.isFinite)) command(p,...args,!!arguments[count]);
            };
            Object.defineProperties(method,{name:{value:name},length:{value:count}});
            owner[name]=method;
        }
    }

    // SVG uses endpoints and flags for an elliptical arc. Convert to the
    // centre form on a unit circle before reusing the Canvas tessellator.
    function svgArc(p,rx,ry,degrees,large,sweep,x,y) {
        if(p.x===x && p.y===y) return;
        if(!rx || !ry) return p.point(x,y);
        rx=Math.abs(rx); ry=Math.abs(ry);
        const angle=(degrees%360)*Math.PI/180, cos=Math.cos(angle), sin=Math.sin(angle);
        const dx=(p.x-x)/2, dy=(p.y-y)/2;
        let u=(cos*dx+sin*dy)/rx, v=(cos*dy-sin*dx)/ry;
        let scale=Math.hypot(u,v);
        if(!scale || !Number.isFinite(scale)) return p.point(x,y);
        if(scale>1) {
            rx*=scale; ry*=scale;
            u/=scale; v/=scale; scale=1;
        }
        const k=(large===sweep?-1:1)*Math.sqrt(1-scale*scale)/scale;
        const cx=v*k, cy=-u*k;
        const centerX=(p.x+x)/2+cos*rx*cx-sin*ry*cy;
        const centerY=(p.y+y)/2+sin*rx*cx+cos*ry*cy;
        const start=Math.atan2(v-cy,u-cx), end=Math.atan2(-v-cy,-u-cx);
        const n=p.length;
        ellipse(p,centerX,centerY,rx,ry,angle,start,end,!sweep,false);
        // Keep the exact endpoint for the next relative command.
        if(p.length===n) return p.point(x,y);
        p.xy[p.length-2]=x;
        p.xy[p.length-1]=y;
    }
    // Read one complete argument group at a time. Stop at malformed data,
    // preserving the valid prefix. Never skip arbitrary text to find numbers.
    function readSVG(p,text) {
        if(text.length>16384) quota();
        const number=/[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/y;
        const arity={M:2,L:2,H:1,V:1,C:6,S:4,Q:4,T:2,A:7};
        let i=0, command="", previous="", controlX=0, controlY=0;
        function space() { while(i<text.length && /[ \t\r\n]/.test(text[i])) i++; }
        while(i<text.length) {
            space();
            if(i===text.length) return;
            const explicit=/[a-zA-Z]/.test(text[i]);
            if(explicit) command=text[i++];
            const op=command.toUpperCase(), relative=command!==op;
            if(!p.length && op!=="M") return;
            if(op==="Z") {
                p.close();
                previous=op; command="";
                continue;
            }
            if(!Object.hasOwn(arity,op)) return;
            const args=[];
            for(let j=0;j<arity[op];j++) {
                space();
                if((j || !explicit) && text[i]===",") { i++; space(); }
                if(op==="A" && (j===3 || j===4)) {
                    if(text[i]!=="0" && text[i]!=="1") return;
                    args.push(+text[i++]);
                } else {
                    number.lastIndex=i;
                    const match=number.exec(text);
                    if(!match || !Number.isFinite(+match[0])) return;
                    args.push(+match[0]);
                    i=number.lastIndex;
                }
            }
            const x=p.x, y=p.y, ox=relative?x:0, oy=relative?y:0;
            const [a,b,c,d,e,f,g]=args;
            switch(op) {
                case "M": p.point(ox+a,oy+b,true); command=relative?"l":"L"; break;
                case "L": p.point(ox+a,oy+b); break;
                case "H": p.point(ox+a,y); break;
                case "V": p.point(x,oy+a); break;
                case "C":
                    controlX=ox+c; controlY=oy+d;
                    cubic(p,ox+a,oy+b,controlX,controlY,ox+e,oy+f);
                    break;
                case "S": {
                    const smooth=previous==="C" || previous==="S";
                    cubic(p,smooth?2*x-controlX:x,smooth?2*y-controlY:y,ox+a,oy+b,ox+c,oy+d);
                    controlX=ox+a; controlY=oy+b;
                    break;
                }
                case "Q":
                    controlX=ox+a; controlY=oy+b;
                    quadratic(p,controlX,controlY,ox+c,oy+d);
                    break;
                case "T": {
                    const smooth=previous==="Q" || previous==="T";
                    controlX=smooth?2*x-controlX:x; controlY=smooth?2*y-controlY:y;
                    quadratic(p,controlX,controlY,ox+a,oy+b);
                    break;
                }
                case "A": svgArc(p,a,b,c,d,e,ox+f,oy+g); break;
            }
            previous=op;
        }
    }

    function evenOdd(rule) {
        if(rule===undefined || rule==="nonzero") return false;
        if(rule==="evenodd") return true;
        throw new TypeError("Invalid fill rule");
    }
    function contains(p,x,y,odd) {
        if(!Number.isFinite(x) || !Number.isFinite(y)) return false;
        let winding=0;
        const boundary=p.edges((ax,ay,bx,by)=>{
            const cross=(x-ax)*(by-ay)-(y-ay)*(bx-ax);
            if(cross===0 && (ax!==bx || ay!==by) &&
               x>=Math.min(ax,bx) && x<=Math.max(ax,bx) &&
               y>=Math.min(ay,by) && y<=Math.max(ay,by)) return true;
            if((ay>y)!==(by>y) && (by>ay?cross<0:cross>0)) winding+=by>ay?1:-1;
        },y);
        return boundary || (odd?!!(winding&1):winding!==0);
    }
    function paint(ctx,p,odd) {
        const canvas=canvasOf.call(ctx), pixels=canvasAPI.pixels(canvas);
        if(!p.length || !pixels || !pixels.length) return;
        const w=canvas.width, h=canvas.height;
        if(!Number.isInteger(w) || !Number.isInteger(h) || w<1 || h<1 ||
           w*h>65536 || w*h*4!==pixels.length) return;
        const copy=ctx.globalCompositeOperation==="copy";
        let left=w, top=h, right=0, bottom=0;
        for(let i=0;i<p.length;i+=2) {
            const x=Math.ceil(p.xy[i]-0.5), y=Math.ceil(p.xy[i+1]-0.5);
            left=Math.min(left,x); top=Math.min(top,y);
            right=Math.max(right,x); bottom=Math.max(bottom,y);
        }
        left=Math.max(0,left); top=Math.max(0,top);
        const width=Math.min(w,right)-left, height=Math.min(h,bottom)-top;
        if(width<=0 || height<=0) {
            if(copy) clearRect.call(ctx,0,0,w,h);
            return;
        }
        // The surface fits 16-bit pixel indices. Count crossings at pixel
        // centres, storing each index once. Bias signed counts so zero
        // always means unseen (at most 4096 edges can touch one sample).
        const changes=new Uint16Array(width*height), events=new Uint16Array(width*height);
        const bias=8192;
        let work=0, count=0;
        p.edges((ax,ay,bx,by)=>{
            if(ay===by) return;
            const first=Math.max(top,Math.ceil(Math.min(ay,by)-0.5));
            const end=Math.min(top+height,Math.ceil(Math.max(ay,by)-0.5));
            if(first>=end) return;
            work+=end-first;
            if(work>524288) quota();
            for(let row=first;row<end;row++) {
                const x=ax+(row+0.5-ay)/(by-ay)*(bx-ax);
                const col=Math.max(0,Math.ceil(x-0.5)-left);
                if(col>=width) continue;
                const index=(row-top)*width+col;
                if(!changes[index]) {
                    events[count++]=index;
                    changes[index]=bias;
                }
                changes[index]+=by>ay?1:-1;
            }
        });
        events.subarray(0,count).sort();
        // Composite the bounding box just once using the existing colour
        // and alpha implementation. Retain covered RGBA words in a clipped
        // snapshot (transparent for "copy"), then publish the masked image.
        // The three scratch buffers take at most 8 bytes per pixel.
        const image=copy?createImageData.call(ctx,width,height):
                         getImageData.call(ctx,left,top,width,height);
        const source=new Uint32Array(pixels.buffer), target=new Uint32Array(image.data.buffer);
        fillRect.call(ctx,left,top,width,height);
        // Iterate over crossings, not every pixel of a large canvas.
        for(let i=0;i<count;) {
            const y=Math.floor(events[i]/width), end=(y+1)*width;
            const offset=(top+y)*w+left-y*width;
            let winding=0;
            do {
                const first=events[i++], last=i<count?Math.min(events[i],end):end;
                winding+=changes[first]-bias;
                if(odd?winding&1:winding) target.set(source.subarray(offset+first,offset+last),first);
            } while(i<count && events[i]<end);
        }
        putImageData.call(ctx,image,left,top);
    }
    Object.assign(proto,{
        beginPath() {
            const p=drawing(this);
            p.length=p.count=0;
        },
        fill(value=undefined,rule=undefined) {
            if(paths.has(value)) paint(this,path(value),evenOdd(rule));
            else paint(this,drawing(this),evenOdd(value));
        },
        isPointInPath(x,y,rule=undefined) {
            const explicit=paths.has(x);
            if(arguments.length<(explicit?3:2)) throw new TypeError("Missing hit test coordinates");
            if(!explicit) return contains(drawing(this),+x,+y,evenOdd(rule));
            canvasOf.call(this);
            return contains(path(x),+y,+rule,evenOdd(arguments[3]));
        }
    });
})();
