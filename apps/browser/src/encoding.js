// UTF-8 buffers stay inside the page. Preserve incomplete scalars on
// streaming input and never split an output sequence in encodeInto.
(() => {
  "use strict";
  class TextEncoder {
    get encoding(){return "utf-8";}
    encode(input=""){
      const text=String(input);
      const out=new Uint8Array(text.length*3);
      const {written}=this.encodeInto(text,out);
      return out.slice(0,written);
    }
    encodeInto(input,dest){
      if(!(dest instanceof Uint8Array))throw new TypeError("Expected a Uint8Array");
      const text=String(input);
      let read=0,written=0;
      while(read<text.length){
        let c=text.codePointAt(read);
        if(c>=0xd800 && c<=0xdfff)c=0xfffd;
        const n=c<128?1:c<2048?2:c<65536?3:4;
        if(written+n>dest.length)break;
        if(n===1)dest[written++]=c;
        else{
          dest[written++]=(n===4?240:n===3?224:192)|(c>>((n-1)*6));
          for(let i=n-2;i>=0;i--)dest[written++]=128|((c>>(i*6))&63);
        }
        read+=c>=65536?2:1;
      }
      return {read,written};
    }
  }
  class TextDecoder {
    constructor(label="utf-8",options={}){
      if(!["utf-8","utf8","unicode-1-1-utf-8"].includes(String(label).trim().toLowerCase()))
        throw new RangeError("Expected UTF-8");
      this.fatal=!!options.fatal;
      this.ignoreBOM=!!options.ignoreBOM;
      this._rest=[];
      this._first=true;
    }
    get encoding(){return "utf-8";}
    decode(input=new Uint8Array(),options={}){
      if(!(input instanceof ArrayBuffer || ArrayBuffer.isView(input)))throw new TypeError("Expected binary input");
      let data=new Uint8Array(input.buffer||input,input.byteOffset||0,input.byteLength);
      if(this._rest.length){
        const joined=new Uint8Array(this._rest.length+data.length);
        joined.set(this._rest);joined.set(data,this._rest.length);
        this._rest=[];data=joined;
      }
      let text="";
      const emit=c=>{
        if(!this._first || this.ignoreBOM || c!==0xfeff)text+=String.fromCodePoint(c);
        this._first=false;
      };
      const fail=()=>{
        if(this.fatal){this._first=true;throw new TypeError("Invalid UTF-8");}
        emit(0xfffd);
      };
      for(let i=0;i<data.length;){
        const start=i, lead=data[i++];
        if(lead<128){emit(lead);continue;}
        if(lead<194 || lead>244){fail();continue;}
        const n=lead<224?1:lead<240?2:3;
        let c=lead&(127>>(n+1));
        let k=0;
        for(;k<n && i<data.length;k++){
          const b=data[i];
          if(b<128 || b>=192 || (k===0 && ((lead===224 && b<160) ||
            (lead===237 && b>=160) || (lead===240 && b<144) || (lead===244 && b>=144))))break;
          c=(c<<6)|(b&63);i++;
        }
        if(k===n)emit(c);
        else if(i===data.length && options.stream){this._rest=data.slice(start);break;}
        else fail();
      }
      if(!options.stream)this._first=true;
      return text;
    }
  }
  const alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const invalid=()=>{throw new DOMException("Invalid base64 character","InvalidCharacterError");};
  function btoa(value){
    const text=String(value);
    let bits=0,n=0,result="";
    for(let i=0;i<text.length;i++){
      const c=text.charCodeAt(i);
      if(c>255)invalid();
      bits=(bits<<8)|c;n+=8;
      while(n>=6){n-=6;result+=alphabet[(bits>>n)&63];}
    }
    if(n)result+=alphabet[(bits<<(6-n))&63];
    return result+"=".repeat((4-result.length%4)%4);
  }
  function atob(value){
    let text=String(value).replace(/[\t\n\f\r ]/g,"");
    if(text.length%4===0)text=text.replace(/={1,2}$/,"");
    if(text.length%4===1)invalid();
    let bits=0,n=0,result="";
    for(const c of text){
      const v=alphabet.indexOf(c);
      if(v===-1)invalid();
      bits=(bits<<6)|v;n+=6;
      if(n>=8){n-=8;result+=String.fromCharCode((bits>>n)&255);}
    }
    return result;
  }
  Object.assign(globalThis,{TextEncoder,TextDecoder,btoa,atob});
})();
