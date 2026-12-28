// A track is a DOM object. Only the browser's native same-origin loader
// may deliver external cues. In particular src is not a second JS fetch.
function cueList(values=[]) {
    const cues=list(values);
    Object.defineProperty(cues,"getCueById",{value:id=>cues.find(c=>c.id===string(id))||null});
    return cues;
}
const captionModes=new Set(["disabled","hidden","showing"]);
const trackKinds=new Set(["subtitles","captions","descriptions","chapters","metadata"]);
class TextTrack extends EventTarget {
    constructor(kind,label="",language="") {
        super();this.kind=kind;this.label=label;this.language=language;
        this.id="";
        this._mode="disabled";
        this.cues=cueList(); this.activeCues=cueList();
    }
    get mode(){return this._mode;}
    set mode(next) {
        next=string(next);
        if(!captionModes.has(next) || next===this._mode) return;
        const media=this._media;
        if(media && this._owner) {
            if(next==="showing") {
                chooseTrack(media,this);
                mediaWrite(media)[6]=this._owner._key;
            }else{
                if(this._mode==="showing") mediaWrite(media)[6]=0;
                this._mode=next;
                this._tick(media.currentTime);
                trackChanged(media);
            }
        }else{
            this._mode=next;
            if(media) {this._tick(media.currentTime);trackChanged(media);}
        }
    }
    addCue(cue) {
        if(!(cue instanceof VTTCue)) throw TypeError("Expected VTTCue");
        if(cue.track) cue.track.removeCue(cue);
        cue.track=this;this.cues.push(cue);
        this.cues.sort((a,b)=>a.startTime-b.startTime || b.endTime-a.endTime);
        this._ends=null;
    }
    removeCue(cue) {
        const i=this.cues.indexOf(cue);
        if(i<0) throw new DOMException("Missing cue","NotFoundError");
        this.cues.splice(i,1);cue.track=null;
        this._ends=null;
    }
    _tick(time) {
        const next=[];
        if(this.mode!=="disabled") {
            let first=0;
            // External tracks arrive sorted. Maximum ends for each prefix
            // permit a seek directly to the first possible active cue,
            // including the case of overlapping subtitles.
            if(this._ends) {
                let hi=this._ends.length;
                while(first<hi) {
                    const mid=(first+hi)>>>1;
                    if(this._ends[mid]<=time) first=mid+1;
                    else hi=mid;
                }
            }
            for(let i=first;i<this.cues.length;i++) {
                const c=this.cues[i];
                if(this._ends && c.startTime>time) break;
                if(c.startTime<=time && c.endTime>time) next.push(c);
            }
        }
        if(next.length===this.activeCues.length && next.every((c,i)=>c===this.activeCues[i])) return;
        const prior=new Set(this.activeCues), current=new Set(next);
        this.activeCues=cueList(next);
        for(const c of prior) if(!current.has(c)) c.dispatchEvent(new Event("exit"));
        for(const c of current) if(!prior.has(c)) c.dispatchEvent(new Event("enter"));
        this.dispatchEvent(new Event("cuechange"));
        this._owner?.dispatchEvent(new Event("cuechange"));
    }
}
class TextTrackList extends EventTarget {
    constructor() { super();this.length=0; }
    *[Symbol.iterator]() { for(let i=0;i<this.length;i++) yield this[i]; }
    getTrackById(id) { return Array.from(this).find(t=>t.id===string(id))||null; }
}
class HTMLTrackElement extends Element {
    constructor(){super("track");}
    get readyState(){return this._state??(this.hasAttribute("src") && this.isConnected?1:0);}
    get kind() {
        const raw=(this.getAttribute("kind")??"subtitles").toLowerCase();
        return trackKinds.has(raw)?raw:"metadata";
    }
    set kind(value){this.setAttribute("kind",value);}
    get srclang(){return this.getAttribute("srclang")??"";}
    set srclang(value){this.setAttribute("srclang",value);}
    get label(){return this.getAttribute("label")??"";}
    set label(value){this.setAttribute("label",value);}
    get default(){return this.hasAttribute("default");}
    set default(value){this.toggleAttribute("default",!!value);}
    get track() {
        if(!this._track) {
            const t=this._track=new TextTrack(this.kind,this.label,this.srclang);
            t.id=this.id;
            t._owner=this;
        }
        const track=this._track;
        const parent=parentOf(this);
        track._media=parent instanceof HTMLMediaElement?parent:null;
        return track;
    }
    _reflect(name) {
        if(name==="src") {
            this._state=undefined;
            this._incoming=null;
            if(this._track) {
                this._track.cues=cueList();
                this._track._ends=null;
                this._track._tick(0);
            }
        }
        if(this._track) {
            const t=this._track;
            t.kind=this.kind;t.label=this.label;t.language=this.srclang;t.id=this.id;
        }
    }
    setAttribute(raw,value) {
        const name=string(raw).toLowerCase(),v=string(value),prior=this.getAttribute(name);
        super.setAttribute(name,v);
        if(prior!==v) this._reflect(name);
    }
    removeAttribute(raw) {
        const name=string(raw).toLowerCase(),had=this.hasAttribute(name);
        super.removeAttribute(name);
        if(had) this._reflect(name);
    }
}
const captionState={NONE:0,LOADING:1,LOADED:2,ERROR:3};
Object.assign(HTMLTrackElement,captionState);
Object.assign(HTMLTrackElement.prototype,captionState);
Object.assign(win,{HTMLTrackElement,TextTrack,TextTrackList,VTTCue,TextTrackCue:VTTCue});

function trackChanged(media) {
    if(media._trackChange) return;
    media._trackChange=true;
    enqueueMicrotask(()=>{
        media._trackChange=false;
        media.textTracks.dispatchEvent(new Event("change"));
    });
}
function trackNotice(tracks,type,track) {
    enqueueMicrotask(()=>{
        const event=new Event(type);
        event.track=track;
        tracks.dispatchEvent(event);
    });
}
function captionChildren(media,notify) {
    const tracks=media._tracks??=new TextTrackList();
    const prior=Array.from(tracks), next=[];
    for(const child of media.childNodes) if(child instanceof HTMLTrackElement) next.push(child.track);
    for(const t of prior) {
        if(!t._owner) next.push(t);
        else if(!next.includes(t)) {
            t._media=null;
            if(notify) trackNotice(tracks,"removetrack",t);
        }
    }
    for(let i=0;i<next.length;i++) {
        tracks[i]=next[i];
        if(notify && !prior.includes(next[i])) trackNotice(tracks,"addtrack",next[i]);
    }
    for(let i=next.length;i<tracks.length;i++) delete tracks[i];
    tracks.length=next.length;
    return tracks;
}
function chooseTrack(media,target) {
    let changed=false;
    for(const track of media.textTracks) {
        if(!track._owner) continue;
        const mode=track===target?"showing":track.mode==="showing"?"disabled":track.mode;
        if(mode!==track.mode) {
            track._mode=mode;
            track._tick(media.currentTime);
            changed=true;
        }
    }
    if(changed) trackChanged(media);
}

// Each cycle carries only a bounded batch of rows. The previous list
// stays visible until the final batch. A detached or reparented <track>
// must never receive an old completion.
function receiveCaption(stamp,owner,key,selected,state,src,offset,rows) {
    now=stamp;
    const media=handles.get(owner);
    if(!(media instanceof HTMLMediaElement)) return;
    const el=handles.get(key);
    if(key && (!(el instanceof HTMLTrackElement) || parentOf(el)!==media ||
        (el.getAttribute("src")??"")!==src)) return;
    if(state===0) {
        chooseTrack(media,selected?el.track:null);
        return;
    }
    if(state===3) {
        el._state=3; el._incoming=null;
        el.dispatchEvent(new Event("error"));
        return;
    }
    if(!offset) {
        el._state=1;
        el._incoming={cues:cueList(),ends:[],last:0};
    }
    const work=el._incoming;
    if(!work || work.cues.length!==offset) return;
    const track=el.track;
    for(const [start,end,text] of rows) {
        const cue=new VTTCue(start/1000,end/1000,text);
        cue.track=track;
        work.cues.push(cue);
        work.ends.push(work.last=Math.max(work.last,cue.endTime));
    }
    if(state===1) return;
    el._incoming=null;
    el._state=2;
    track.cues=work.cues;track._ends=work.ends;
    if(selected) chooseTrack(media,track);
    track._tick(media.currentTime);
    el.dispatchEvent(new Event("load"));
}
