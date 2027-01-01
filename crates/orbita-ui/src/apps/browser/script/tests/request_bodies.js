(async group=>{
    const make=(body,headers)=>new Request("/item",{method:"POST",body,headers});
    const expect=ok=>{if(!ok) throw Error(group)};
    const fails=(fn,kind=TypeError)=>{
        try {fn();} catch(e){return e instanceof kind;}
        return false;
    };
    const denied=async promise=>{
        try {await promise;} catch(e){return e instanceof TypeError;}
        return false;
    };
    if(group==="reads") {
        const get=new Request("/empty");
        expect(get.body===null && await get.text()==="" && (await get.bytes()).length===0 && !get.bodyUsed);
        const req=make('{"text":"Здравствуйте"}',{"Content-Type":"application/json"});
        const copy=req.clone();
        expect(req.body instanceof ReadableStream && req.body===req.body && req.body!==copy.body);
        expect(Object.prototype.toString.call(req)==="[object Request]");
        const parsed=req.json();
        expect(req.bodyUsed && !copy.bodyUsed && !Reflect.set(req,"bodyUsed",false));
        expect((await parsed).text==="Здравствуйте" && await denied(req.text()));
        expect(fails(()=>req.clone()) && fails(()=>new Request(req)));
        const blob=await copy.blob();
        expect(blob.type==="application/json" && (await blob.text())==='{"text":"Здравствуйте"}');
    }
    if(group==="bytes") {
        const bytes=make("Aä🪐");
        const other=bytes.clone();
        const got=await bytes.bytes(),copy=new Uint8Array(await other.arrayBuffer());
        expect(got.length===7 && String(got)===String(copy));
        got[0]=0;
        expect(copy[0]===65);
        const params=new URLSearchParams([["k","a b"],["k","二"],["empty",""]]);
        const req=make(params);
        params.set("k","later");
        const data=await req.formData();
        expect(data instanceof FormData && data.getAll("k").join("|")==="a b|二" && data.get("empty")==="");
        expect(await denied(make("plain").formData()));
    }
    if(group==="locks") {
        const req=make("transfer");
        const stream=req.body, reader=stream.getReader();
        expect(!req.bodyUsed && fails(()=>req.clone()) && fails(()=>new Request(req)));
        expect(await denied(req.text()) && await denied(fetch(req)));
        reader.releaseLock();
        const next=new Request(req);
        expect(req.bodyUsed && stream.locked && await denied(fetch(req)));
        expect(await next.text()==="transfer");
        const cancelled=make("cancelled");
        await cancelled.body.cancel();
        expect(cancelled.bodyUsed && await denied(fetch(cancelled)));
    }
    if(group==="dispatch") {
        const req=make("wire");
        const independent=req.clone();
        const reader=independent.body.getReader();
        expect((await reader.read()).value.length===4);
        reader.releaseLock();
        expect(independent.bodyUsed && !req.bodyUsed);
        expect(!Reflect.set(independent.body,"_used",false));
        expect(await denied(fetch(independent)));
        fetch(req).catch(()=>{});
        expect(req.bodyUsed && req.body.locked && await denied(fetch(req)));
        expect(fails(()=>req.clone()) && await denied(req.text()));
    }
    if(group==="unicode") {
        // The body is a USVString even when the source has lone surrogates.
        const input="a\ud800b\udc00%20", normalized="a\ufffdb\ufffd%20";
        const req=make(input);
        expect(await req.clone().text()===normalized && await req.text()===normalized);
        const astral="🪐".repeat(3072);
        expect(make(astral).clone() instanceof Request);
        expect(fails(()=>make(astral+"x"),RangeError));
        expect(fails(()=>make("x".repeat(12289)),RangeError));
        expect(fails(()=>new Request(make("ok"),{body:"界".repeat(4097)}),RangeError));
    }
    if(group==="limits") {
        const full="π".repeat(6144);
        const req=make(full);
        expect((await req.bytes()).length===12288);
        expect(fails(()=>make(full+"x"),RangeError));
        expect(fails(()=>make(new Uint8Array(12289)),RangeError) && fails(()=>make(new FormData())));
        expect(fails(()=>new Request("/item",{body:"no"})));
    }
})(requestCase).then(()=>{requestResult=1;},()=>{requestResult=-1;});
