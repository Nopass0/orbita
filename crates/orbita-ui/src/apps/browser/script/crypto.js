// Included by both QuickJS bootstraps before the first page script runs.
const webRandomBytes=globalThis.__orbitaRandom;
delete globalThis.__orbitaRandom;
function installCrypto(win,DOMException,location) {
    const U8=Uint8Array, isView=ArrayBuffer.isView, apply=Reflect.apply;
    const tag=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(U8.prototype),Symbol.toStringTag).get;
    const illegal=TypeError;
    function generate(array) {
        const status=webRandomBytes(array);
        if(status===1) throw new DOMException("Random byte quota exceeded","QuotaExceededError");
        if(status!==0) throw new DOMException("Secure random source unavailable","OperationError");
        return array;
    }
    const token={};
    class Crypto {
        constructor(key) { if(key!==token) throw new illegal("Illegal constructor"); }
        getRandomValues(array) {
            if(this!==crypto || !isView(array)) throw new illegal("Expected an integer typed array");
            // Calling the intrinsic getter ignores a forged Symbol.toStringTag,
            // constructor, byteLength, byteOffset or buffer on the input.
            switch(apply(tag,array,[])) {
            case "Int8Array": case "Uint8Array": case "Uint8ClampedArray":
            case "Int16Array": case "Uint16Array": case "Int32Array": case "Uint32Array":
            case "BigInt64Array": case "BigUint64Array":
                return generate(array);
            default:
                throw new DOMException("Expected an integer typed array","TypeMismatchError");
            }
        }
    }
    const crypto=new Crypto(token);
    const host=location.hostname.toLowerCase().replace(/\.$/,"");
    const loopback=host==="localhost" || host.endsWith(".localhost") || host==="[::1]" ||
        (/^127(?:\.\d{1,3}){3}$/.test(host) && host.split(".").every(n=>Number(n)<256));
    const secure=location.protocol==="https:" || (location.protocol==="http:" && loopback);
    if(secure) {
        const hex="0123456789abcdef";
        const randomUUID={
            randomUUID() {
                if(this!==crypto) throw new illegal("Illegal invocation");
                const bytes=generate(new U8(16));
                bytes[6]=(bytes[6]&15)|64;
                bytes[8]=(bytes[8]&63)|128;
                let result="";
                for(let i=0;i<16;i++) {
                    if(i===4 || i===6 || i===8 || i===10) result+="-";
                    result+=hex[bytes[i]>>4]+hex[bytes[i]&15];
                }
                return result;
            }
        }.randomUUID;
        Object.defineProperty(Crypto.prototype,"randomUUID",{value:randomUUID,writable:true,enumerable:true,configurable:true});
    }
    Object.defineProperty(Crypto.prototype,"getRandomValues",{enumerable:true});
    Object.defineProperty(Crypto.prototype,Symbol.toStringTag,{value:"Crypto",configurable:true});
    Object.defineProperties(win,{
        Crypto:{value:Crypto,configurable:true,writable:true},
        crypto:{get:()=>crypto,configurable:true,enumerable:true},
        isSecureContext:{value:secure,enumerable:true}
    });
    return secure;
}
