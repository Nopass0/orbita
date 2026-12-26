// An origin-clean software surface. No external image, URL or native handle
// can be passed in. The only output is a checked PNG for the reader.
(() => {
  "use strict";
  globalThis.__installCanvas = (HTMLElement, changed, error, parse, png) => {
    const surfaces = new WeakMap(), contexts = new WeakMap();
    const ctor = Symbol();
    const valid = (w,h) => w>=0 && h>=0 && w<=2048 && h<=2048 && w*h<=65536;
    const dimension = (canvas, key, fallback) => {
      const match = /^\s*\+?(\d+)/.exec(canvas.getAttribute(key) ?? "");
      const n = Number(match?.[1]);
      return n<=2147483647 ? n : fallback;
    };
    const reset = (state) => {
      const {width, height} = state.canvas;
      state.width=width;
      state.height=height;
      state.stack=[];
      state.style={alpha:1, fill:"000000ff", mode:"source-over"};
      state.pixels=valid(width,height) ? new Uint8ClampedArray(width*height*4) : null;
      state.url=null;
      changed(state.canvas);
    };
    function stateOf(ctx) {
      const value=contexts.get(ctx);
      if (!value) throw new TypeError("Expected CanvasRenderingContext2D");
      if (value.width!==value.canvas.width || value.height!==value.canvas.height) reset(value);
      return value;
    }
    function dirty(state) {
      state.url=null;
      changed(state.canvas);
    }
    function dimensionError() { throw error("IndexSizeError","Invalid ImageData dimensions"); }
    class ImageData {
      constructor(data, width, height) {
        if (!(data instanceof Uint8ClampedArray)) {
          height=width>>>0;
          width=data>>>0;
          if (!width || !height || !valid(width,height)) dimensionError();
          data=new Uint8ClampedArray(4*width*height);
        } else {
          width=width>>>0;
          if (!width || !data.length || data.length%(4*width)) dimensionError();
          const rows=data.length/(4*width);
          if ((height!==undefined && (height>>>0)!==rows) || !valid(width,rows)) dimensionError();
          height=rows;
        }
        Object.defineProperties(this,{
          data:{value:data},width:{value:width},height:{value:height},colorSpace:{value:"srgb"}
        });
      }
    }
    function color(value) {
      const raw=parse("color\n",String(value));
      return raw && /^[\da-f]{8}$/.test(raw) ? raw : null;
    }
    function channels(hex) {
      return [0,2,4,6].map(i=>parseInt(hex.slice(i,i+2),16));
    }
    function css(hex) {
      if (hex.endsWith("ff")) return "#"+hex.slice(0,6);
      const [r,g,b,a]=channels(hex);
      return "rgba("+[r,g,b,Math.round(a/255*1000)/1000].join(", ")+")";
    }
    function area(x,y,w,h) {
      x=Math.trunc(x); y=Math.trunc(y); w=Math.trunc(w); h=Math.trunc(h);
      if (![x,y,w,h].every(Number.isFinite)) return null;
      if (w<0) { x+=w; w=-w; }
      if (h<0) { y+=h; h=-h; }
      return [x,y,w,h];
    }
    function paint(state, rect, hex) {
      const {pixels,width,height,style}=state;
      if (!pixels || !rect) return;
      const [x,y,w,h]=rect, left=Math.max(x,0), right=Math.min(x+w,width);
      const top=Math.max(y,0), bottom=Math.min(y+h,height);
      if (left>=right || top>=bottom) return;
      const [r,g,b,a]=hex ? channels(hex) : [0,0,0,0];
      const alpha=style.alpha*a/255;
      if (!hex || alpha===1 || style.mode==="copy") {
        if (hex && style.mode==="copy") pixels.fill(0);
        const row=new Uint8ClampedArray((right-left)*4);
        if (hex && alpha>0) {
          const pixel=[r,g,b,Math.round(255*alpha)];
          for(let offset=0;offset<row.length;offset+=4) row.set(pixel,offset);
        }
        for(let cy=top;cy<bottom;cy++) pixels.set(row,(cy*width+left)*4);
      } else if (alpha>0) {
        for(let cy=top;cy<bottom;cy++) for(let cx=left;cx<right;cx++) {
          const i=(cy*width+cx)*4, under=(1-alpha)*pixels[i+3]/255;
          const out=alpha+under;
          pixels[i]=(alpha*r+under*pixels[i])/out;
          pixels[i+1]=(alpha*g+under*pixels[i+1])/out;
          pixels[i+2]=(alpha*b+under*pixels[i+2])/out;
          pixels[i+3]=out*255;
        }
      }
      dirty(state);
    }
    function copyRect(src, dst, x,y,w,h,dx,dy) {
      const left=Math.max(x,0,-dx), top=Math.max(y,0,-dy);
      const right=Math.min(x+w,src.width,dst.width-dx);
      const bottom=Math.min(y+h,src.height,dst.height-dy);
      if (left>=right || top>=bottom) return;
      for(let row=top;row<bottom;row++) {
        const pos=row*src.width;
        dst.data.set(src.data.subarray(4*(pos+left),4*(pos+right)),
                     4*((row+dy)*dst.width+left+dx));
      }
    }
    class CanvasRenderingContext2D {
      constructor(token) {
        if (token!==ctor) throw new TypeError("Illegal constructor");
      }
      get canvas() { return stateOf(this).canvas; }
      get fillStyle() { return css(stateOf(this).style.fill); }
      set fillStyle(value) { const c=color(value); if (c) stateOf(this).style.fill=c; }
      get globalAlpha() { return stateOf(this).style.alpha; }
      set globalAlpha(value) {
        const n=Number(value);
        if (n>=0 && n<=1) stateOf(this).style.alpha=n;
      }
      get globalCompositeOperation() { return stateOf(this).style.mode; }
      set globalCompositeOperation(value) {
        if(value==="source-over" || value==="copy") stateOf(this).style.mode=value;
      }
      save() {
        const state=stateOf(this);
        if(state.stack.length<64) state.stack.push({...state.style});
      }
      restore() { const state=stateOf(this);state.style=state.stack.pop() || state.style; }
      reset() { reset(stateOf(this)); }
      fillRect(x,y,w,h) {
        const state=stateOf(this);
        paint(state,area(x,y,w,h),state.style.fill);
      }
      clearRect(x,y,w,h) { paint(stateOf(this),area(x,y,w,h),null); }
      createImageData(w,h) {
        if (w instanceof ImageData) return new ImageData(w.width,w.height);
        return new ImageData(Math.abs(Math.trunc(w)),Math.abs(Math.trunc(h)));
      }
      getImageData(x,y,w,h) {
        const state=stateOf(this), rect=area(x,y,w,h);
        if (!rect) dimensionError();
        [x,y,w,h]=rect;
        const result=new ImageData(w,h);
        if (state.pixels) copyRect({data:state.pixels,width:state.width,height:state.height},
                                   result,x,y,w,h,-x,-y);
        return result;
      }
      putImageData(image,dx,dy,x=0,y=0,w=image.width,h=image.height) {
        if (!(image instanceof ImageData)) throw new TypeError("Expected ImageData");
        const state=stateOf(this), rect=area(x,y,w,h);
        dx=Math.trunc(dx);dy=Math.trunc(dy);
        if (!state.pixels || !rect || !Number.isFinite(dx) || !Number.isFinite(dy)) return;
        copyRect(image,{data:state.pixels,width:state.width,height:state.height},...rect,dx,dy);
        dirty(state);
      }
    }
    function encode(node) {
      const context=surfaces.get(node);
      if (!context) return null;
      const state=stateOf(context), {width,height,pixels}=state;
      if (!width || !height || !pixels) return null;
      if (!state.url && png) return state.url=png(width,height,pixels);
      if (!state.url) {
        const chunks=[];
        for(let i=0;i<pixels.length;i+=512)
          chunks.push(String.fromCharCode(...pixels.subarray(i,i+512)));
        state.url=parse("canvas\n"+width+"x"+height,globalThis.btoa(chunks.join("")));
      }
      return state.url;
    }
    class HTMLCanvasElement extends HTMLElement {
      constructor() { super("canvas"); }
      get width() { return dimension(this,"width",300); }
      set width(v) { this.setAttribute("width",Number(v)>>>0); }
      get height() { return dimension(this,"height",150); }
      set height(v) { this.setAttribute("height",Number(v)>>>0); }
      setAttribute(key,value) {
        super.setAttribute(key,value);
        if (surfaces.has(this) && /^(width|height)$/i.test(key))
          reset(contexts.get(surfaces.get(this)));
      }
      removeAttribute(key) {
        super.removeAttribute(key);
        if (surfaces.has(this) && /^(width|height)$/i.test(key))
          reset(contexts.get(surfaces.get(this)));
      }
      getContext(kind) {
        if (kind!=="2d" || !valid(this.width,this.height)) return null;
        if (!surfaces.has(this)) {
          const context=new CanvasRenderingContext2D(ctor), state={canvas:this};
          reset(state);
          contexts.set(context,state);
          surfaces.set(this,context);
        }
        return surfaces.get(this);
      }
      toDataURL() { this.getContext("2d");return encode(this) || "data:,"; }
    }
    Object.assign(globalThis,{HTMLCanvasElement,CanvasRenderingContext2D,ImageData});
    return {create:()=>new HTMLCanvasElement(),encode,pixels(canvas) {
      const context=surfaces.get(canvas);
      return context ? stateOf(context).pixels : null;
    }};
  };
})();
