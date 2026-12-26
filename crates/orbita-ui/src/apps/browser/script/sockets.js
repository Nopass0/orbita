// Secure browser sockets. Only the native host owns connections, TLS, DNS,
// cookies policy and masking. The JS realm exchanges bounded messages.
const socketStates=new WeakMap(), socketTargets=new Map();
let socketSerial=0, socketBytes=0;
function queueSocket(id, op, value, bytes=0) {
    if (requests.length>=16 || bytes>65536 || socketBytes+bytes>131072)
        throw new DOMException("WebSocket queue limit","QuotaExceededError");
    requests.push(["ws",id,op,value]);
    socketBytes+=bytes;
}
class CloseEvent extends Event {
    constructor(type,init={}) {
        super(type,init);
        this.code=Number(init.code||0)&65535;
        this.reason=string(init.reason??"");
        this.wasClean=!!init.wasClean;
    }
}
class WebSocket extends EventTarget {
    constructor(input,protocols=[]) {
        super();
        if(!arguments.length) throw TypeError("WebSocket URL required");
        const raw=string(input), url=URL.parse(raw,doc.baseURI);
        if(!url || raw.includes("#") || !/^(?:https?|wss?):$/.test(url.protocol))
            throw new DOMException("Invalid WebSocket URL","SyntaxError");
        if(url.protocol==="ws:" || url.protocol==="http:")
            throw new DOMException("Secure WebSocket required","SecurityError");
        const address=url.href.replace(/^https:/,"wss:");
        if(address.length>2048) throw new DOMException("URL limit","SyntaxError");
        const offered=[];
        for(const item of typeof protocols==="string"?[protocols]:protocols) {
            const name=string(item);
            if(offered.length>=16 || name.length>128 ||
                !/^[a-z0-9!#$%&'*+.^_\x60|~-]+$/i.test(name) || offered.includes(name))
                throw new DOMException("Invalid WebSocket subprotocol","SyntaxError");
            offered.push(name);
        }
        if(socketTargets.size>=4 || socketSerial===2147483647)
            throw new DOMException("WebSocket limit","QuotaExceededError");
        const id=++socketSerial;
        queueSocket(id,0,[address,offered]);
        socketTargets.set(id,this);
        socketStates.set(this,{id,address,origin:"wss://"+url.host,state:0,buffer:0,protocol:"",binary:"blob"});
        this.onopen=this.onclose=this.onmessage=this.onerror=null;
    }
    get url() {return socketStates.get(this).address;}
    get readyState() {return socketStates.get(this).state;}
    get protocol() {return socketStates.get(this).protocol;}
    get extensions() {return "";}
    get bufferedAmount() {return socketStates.get(this).buffer;}
    get binaryType() {return socketStates.get(this).binary;}
    set binaryType(value) {
        if(value==="arraybuffer" || value==="blob") socketStates.get(this).binary=value;
    }
    send(value) {
        const s=socketStates.get(this);
        if(!s.state) throw new DOMException("WebSocket connecting","InvalidStateError");
        if(!arguments.length) throw TypeError("Message required");
        const binary=blobBytes.has(value) || ArrayBuffer.isView(value) || value instanceof ArrayBuffer;
        const bytes=binary?dataPart(value):encodeBytes(string(value));
        if(s.state===1) {
            if(bytes.length>65536 || s.buffer+bytes.length>131072)
                throw new DOMException("WebSocket queue limit","QuotaExceededError");
            queueSocket(s.id,binary?2:1,codec(6,bytes),bytes.length);
        }
        s.buffer+=bytes.length;
    }
    close(code,reason="") {
        const s=socketStates.get(this);
        if(code!==undefined) {
            code=Number(code)&65535;
            if(code!==1000 && (code<3000 || code>4999))
                throw new DOMException("Invalid close code","InvalidAccessError");
        }
        reason=string(reason);
        if(encodeBytes(reason).length>123)
            throw new DOMException("Close reason limit","SyntaxError");
        if(s.state>1) return;
        if(s.state===0) queueSocket(s.id,4,null);
        else queueSocket(s.id,3,[code??(reason?1000:null),reason]);
        s.state=2;
    }
}
for(const [name,value] of Object.entries({CONNECTING:0,OPEN:1,CLOSING:2,CLOSED:3})) {
    Object.defineProperty(WebSocket,name,{value,enumerable:true});
    Object.defineProperty(WebSocket.prototype,name,{value,enumerable:true});
}
function receiveSocket(id,op,value,detail) {
    const target=socketTargets.get(id);
    if(!target) return;
    const s=socketStates.get(target);
    if(op===0) {
        if(s.state!==0) return;
        s.state=1;
        s.protocol=value;
        target.dispatchEvent(new Event("open"));
    }else if(op===1 || op===2) {
        if(s.state!==1) return;
        let data=value;
        if(op===2) {
            const bytes=base64(value,5);
            data=s.binary==="arraybuffer"?bytes.buffer:new Blob([bytes]);
        }
        target.dispatchEvent(new MessageEvent("message",{data,origin:s.origin}));
    }else if(op===5) {
        s.buffer=Math.max(0,s.buffer-value);
    }else if(op===3 || op===4) {
        socketTargets.delete(id);
        s.state=3;
        if(op===4) target.dispatchEvent(new Event("error"));
        target.dispatchEvent(new CloseEvent("close",{
            code:op===4?1006:value,reason:op===4?"":detail,wasClean:op===3
        }));
    }
}
Object.assign(win,{WebSocket,CloseEvent});
