// Demand-driven byte streams. A reader must ask for the next chunk. The
// native side accepts only the response ID of this document, never a system
// ticket or a string naming the network, a file or another process.
const disturbedStreams=new WeakSet();
class ReadableStreamDefaultController {
    constructor(stream){this._stream=stream;}
    get desiredSize() {
        const s=this._stream;
        return s._failed?null:s._done?0:s._high-s._buffer.length;
    }
    close() {
        const s=this._stream;
        if(s._done || s._failed) throw TypeError("Already closed");
        s._done=true;
        s._flush();
    }
    enqueue(value) {
        const s=this._stream;
        if(s._done || s._failed) throw TypeError("Closed stream");
        if(s._buffer.length>=64) {
            this.error(new RangeError("Stream buffer limit"));
            throw s._failure;
        }
        ++s._version;
        s._buffer.push(value);
        s._flush();
    }
    error(reason){
        const s=this._stream;
        if(s._failed || s._done) return;
        // Abort reasons, including false, 0 and null, are data, not state.
        s._failed=true;
        s._failure=reason;
        s._buffer.length=0;
        s._flush();
    }
}
class ReadableStreamDefaultReader {
    constructor(stream) {
        if(!(stream instanceof ReadableStream) || stream.locked) throw TypeError("Locked stream");
        this._stream=stream;
        stream._reader=this;
        this._reset();
        stream._flush();
    }
    _reset() {
        this.closed=new Promise((resolve,reject)=>{this._close=resolve;this._error=reject;});
        this.closed.catch(()=>{});
    }
    read() {
        return new Promise((resolve,reject)=>{
            const s=this._stream;
            if(!s || s._waiting.length>=32) throw TypeError("Reader unavailable");
            disturbedStreams.add(s);
            s._waiting.push({resolve,reject});
            s._flush();
        });
    }
    async cancel(reason){
        if(!this._stream) throw TypeError("Reader released");
        return this._stream._cancel(reason);
    }
    releaseLock() {
        const s=this._stream;
        if(!s) return;
        if(s._done || s._failed) this._reset();
        const error=TypeError("Reader released");
        this._error(error);
        for(const item of s._waiting.splice(0)) item.reject(error);
        s._reader=null;
        this._stream=null;
    }
}
class ReadableStream {
    constructor(source={},strategy={}) {
        if(source.type!==undefined && source.type!=="bytes") throw RangeError("Unsupported stream type");
        this._source=source;
        this._controller=new ReadableStreamDefaultController(this);
        this._high=Number(strategy.highWaterMark??(source.type==="bytes"?0:1));
        if(!(this._high>=0)) throw RangeError("Invalid queue size");
        this._buffer=[];
        this._waiting=[];
        this._version=0;
        this._reader=null;
        this._done=false;
        this._pulling=true;
        this._failed=false;
        Promise.resolve(source.start?.(this._controller)).then(()=>{
            this._pulling=false;
            this._flush();
        },e=>this._controller.error(e));
    }
    get _used() {return disturbedStreams.has(this);}
    get locked() {return !!this._reader;}
    getReader(opts={}) {
        if(opts.mode!==undefined) throw TypeError("Only a default reader is available");
        return new ReadableStreamDefaultReader(this);
    }
    async cancel(reason) {
        if(this.locked) throw TypeError("Locked stream");
        return this._cancel(reason);
    }
    async _cancel(reason) {
        disturbedStreams.add(this);
        if(this._failed) throw this._failure;
        const open=!this._done;
        this._done=true;
        this._buffer.length=0;
        this._flush();
        if(open) await this._source.cancel?.(reason);
    }
    _flush() {
        for(const wait=this._waiting;wait.length && this._buffer.length;)
            wait.shift().resolve({done:false,value:this._buffer.shift()});
        if(this._failed || this._done && !this._buffer.length) {
            if(this._failed) this._reader?._error(this._failure);
            else this._reader?._close();
            for(const item of this._waiting.splice(0))
                this._failed?item.reject(this._failure):item.resolve({done:true,value:undefined});
            return;
        }
        if(this._done || this._pulling || !this._waiting.length || !this._source.pull) return;
        this._pulling=true;
        const version=this._version;
        Promise.resolve().then(()=>this._source.pull(this._controller)).then(()=>{
            this._pulling=false;
            // A producer may have returned in order to enqueue asynchronously.
            // Do not poll it continuously in an idle document.
            if(version!==this._version) this._flush();
        },e=>this._controller.error(e));
    }
    async *values(options={}) {
        const reader=this.getReader();
        let done=false;
        try {
            for(;;) {
                const item=await reader.read();
                if(item.done) {done=true; return;}
                yield item.value;
            }
        } finally {
            try { if(!done && !options.preventCancel) await reader.cancel(); }
            finally { reader.releaseLock(); }
        }
    }
    [Symbol.asyncIterator]() {return this.values();}
    tee() {
        const input=this.getReader(), destinations=[null,null];
        let current=null;
        const pull=()=>{
            if(!current) current=input.read().then(({done,value})=>{
                for(const sink of destinations) if(sink) {
                    if(done) sink.close();
                    else sink.enqueue(value instanceof Uint8Array?value.slice():value);
                }
            }).catch(e=>{for(const c of destinations) c?.error(e);}).finally(()=>{current=null;});
            return current;
        };
        return [0,1].map(index=>new ReadableStream({
            start(c){destinations[index]=c;},
            pull,
            cancel(reason){destinations[index]=null;if(!destinations.some(Boolean)) return input.cancel(reason);}
        }));
    }
}

function memoryStream(data,signal) {
    let at=0,stop;
    const clear=()=>{if(stop) signal.steps.delete(stop);};
    return new ReadableStream({
        type:"bytes",
        start(controller) {
            if(!signal) return;
            stop=()=>controller.error(signal.reason);
            if(signal.aborted) stop();
            else signal.steps.set(stop,stop);
        },
        cancel:clear,
        pull(controller) {
            if(typeof data==="string") data=encodeBytes(data);
            if(at<data.length) {
                const next=at+65536;
                controller.enqueue(data.slice(at,next));
                at=next;
            }
            if(at>=data.length) {clear();controller.close();}
        }
    });
}

Object.assign(win,{ReadableStream,ReadableStreamDefaultController,ReadableStreamDefaultReader});
