// The SDK reader and the compositor use the same origin-clean canvas API.
// The linked browser sends bounded RGBA bytes, never base64 or a URL, for
// ordinary paints. Only explicit toDataURL calls request PNG conversion.
const nativeCanvas=win.__orbitaCanvas;
const canvasChanges=new Set();
function queueCanvas(node) {
    if(canvasChanges.size<8 && node.isConnected) canvasChanges.add(node);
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
