// Compact locale support for the two built-in UI languages. Formatters
// capture the active language when constructed, like other Intl objects.
if(!win.Intl) {
    function locales(values) {
        if(values===undefined) return [];
        const out=[];
        for(const value of typeof values==="string"?[values]:Array.from(values)) {
            const raw=string(value);
            if(!/^[a-z]{2,3}(?:-[a-z0-9]{2,8})*$/i.test(raw)) throw RangeError("Invalid language tag");
            const parts=raw.toLowerCase().split("-");
            if(parts[1]?.length===2) parts[1]=parts[1].toUpperCase();
            const tag=parts.join("-");
            if(!out.includes(tag)) out.push(tag);
        }
        return out;
    }
    function supportedLocalesOf(values) {
        return locales(values).filter(tag=>/^(?:ru|en)(?:-|$)/.test(tag));
    }
    function localeOf(values) {
        if(values!==undefined) {
            const known=supportedLocalesOf(values)[0];
            if(known) return known;
        }
        const active=win.navigator?.language;
        return active && /^(?:ru|en)(?:-|$)/.test(active)?active:"en";
    }
    function digits(value,min,max) {
        const n=Math.floor(Number(value));
        if(!(n>=min && n<=max)) throw RangeError("Invalid digit count");
        return n;
    }
    // Shift the shortest decimal spelling before rounding. Multiplying
    // the binary float by 100 makes decimal midpoints such as 1.005 drift.
    function decimal(value,places,percent) {
        if(Number.isSafeInteger(value) || typeof value==="bigint")
            return [string(value)+(percent && value!=0?"00":""),""];
        const [base,exp]=string(value).split("e");
        let [a,b=""]=base.split(".");
        const point=a.length+Number(exp??0)+(percent?2:0);
        const text=a+b;
        a=point<=0?"0":text.slice(0,point).padEnd(point,"0").replace(/^0+(?=[0-9])/,"");
        b=point<=0?"0".repeat(-point)+text:text.slice(point);
        if(b.length<=places) return [a,b];
        const up=b.charCodeAt(places)>=53;
        b=b.slice(0,places);
        if(!up) return [a,b];
        const rounded=string(BigInt(a+b)+1n).padStart(places+1,"0");
        return places?[rounded.slice(0,-places),rounded.slice(-places)]:[rounded,""];
    }
    class NumberFormat {
        static supportedLocalesOf(v) { return supportedLocalesOf(v); }
        constructor(values,options={}) {
            const locale=localeOf(values),style=options.style??"decimal";
            if(style!=="decimal" && style!=="percent") throw RangeError("Unsupported number style");
            const min=digits(options.minimumFractionDigits??0,0,20);
            const max=digits(options.maximumFractionDigits??Math.max(min,style==="percent"?0:3),min,20);
            this._options={locale,style,numberingSystem:"latn",
                minimumFractionDigits:min,maximumFractionDigits:max,
                minimumIntegerDigits:digits(options.minimumIntegerDigits??1,1,21),
                useGrouping:options.useGrouping!==false};
            this._ru=locale.startsWith("ru");
        }
        resolvedOptions() { return {...this._options}; }
        get format() {
            return this._format??=(value=>{
                const o=this._options;
                if(Number.isSafeInteger(value) && value>=0 && !Object.is(value,-0) &&
                   !o.minimumFractionDigits && o.minimumIntegerDigits===1 && o.style==="decimal") {
                    let s=string(value);
                    if(o.useGrouping) {
                        const group=this._ru?"\u00A0":",";
                        for(let i=s.length-3;i>0;i-=3) s=s.slice(0,i)+group+s.slice(i);
                    }
                    return s;
                }
                return this.formatToParts(value).map(p=>p.value).join("");
            });
        }
        formatToParts(value) {
            const o=this._options,big=typeof value==="bigint";
            let v=big?value:Number(value);
            const parts=[];
            if(v<0 || Object.is(v,-0)) {
                parts.push({type:"minusSign",value:"-"});
                v=-v;
            }
            if(!big && !Number.isFinite(v)) {
                const bad=Number.isNaN(v);
                parts.push({type:bad?"nan":"infinity",value:bad?(this._ru?"не число":"NaN"):"∞"});
            }else{
                let [whole,tail]=decimal(v,o.maximumFractionDigits,o.style==="percent");
                whole=whole.padStart(o.minimumIntegerDigits,"0");
                while(tail.length>o.minimumFractionDigits && tail.endsWith("0")) tail=tail.slice(0,-1);
                tail=tail.padEnd(o.minimumFractionDigits,"0");
                let index=0;
                if(o.useGrouping) {
                    for(let i=whole.length%3||3;i<whole.length;i+=3) {
                        parts.push({type:"integer",value:whole.slice(index,i)},
                            {type:"group",value:this._ru?"\u00A0":","});
                        index=i;
                    }
                }
                parts.push({type:"integer",value:whole.slice(index)});
                if(tail) parts.push({type:"decimal",value:this._ru?",":"."},{type:"fraction",value:tail});
            }
            if(o.style==="percent") {
                if(this._ru) parts.push({type:"literal",value:"\u00A0"});
                parts.push({type:"percentSign",value:"%"});
            }
            return parts;
        }
    }
    const enMonths="January February March April May June July August September October November December".split(" ");
    const ruMonths="января февраля марта апреля мая июня июля августа сентября октября ноября декабря".split(" ");
    const ruShort="янв. февр. мар. апр. мая июн. июл. авг. сент. окт. нояб. дек.".split(" ");
    const dayNames=["Sunday Monday Tuesday Wednesday Thursday Friday Saturday".split(" "),
        "воскресенье понедельник вторник среда четверг пятница суббота".split(" ")];
    class DateTimeFormat {
        static supportedLocalesOf(v) { return supportedLocalesOf(v); }
        constructor(values,options={}) {
            const locale=localeOf(values);
            const zone=options.timeZone??"UTC";
            if(!/^(utc|gmt|etc\/utc)$/i.test(zone)) throw RangeError("Unsupported time zone");
            const style=options.dateStyle;
            if(style && !["full","long","medium","short"].includes(style)) throw RangeError("Invalid dateStyle");
            this._options={locale,calendar:"gregory",numberingSystem:"latn",timeZone:"UTC"};
            for(const key of ["dateStyle","timeStyle","day","month","year","weekday","hour","minute","second","hour12"])
                if(options[key]!==undefined) this._options[key]=options[key];
            this._ru=locale.startsWith("ru");
            this._us=!this._ru && !/en-(GB|AU|NZ|IE)/.test(locale);
        }
        resolvedOptions() { return {...this._options}; }
        get format() { return this._format??=(date=>this.formatToParts(date).map(p=>p.value).join("")); }
        formatToParts(value) {
            const d=new Date(value===undefined?Date.now():Number(value)),o=this._options;
            if(!Number.isFinite(d.getTime())) throw RangeError("Invalid time value");
            const ru=this._ru,us=this._us,parts=[];
            const add=(type,value)=>parts.push({type,value:string(value)});
            const literal=s=>add("literal",s);
            const pad=i=>string(i).padStart(2,"0");
            const time=o.timeStyle || o.hour || o.minute || o.second;
            const weekday=o.weekday || (o.dateStyle==="full"?"long":null);
            if(weekday) {
                const name=dayNames[+ru][d.getUTCDay()];
                add("weekday",weekday==="long"?name:name.slice(0,weekday==="narrow"?1:3));
            }
            if(o.dateStyle || o.year || o.month || o.day || (!time&&!weekday)) {
                if(parts.length) literal(", ");
                const style=o.dateStyle,m=d.getUTCMonth(),y=d.getUTCFullYear(),day=d.getUTCDate();
                const all=style || (!o.year&&!o.month&&!o.day);
                const useName=style?style!=="short":o.month==="short"||o.month==="long";
                const long=style?style==="long" || style==="full":o.month==="long";
                const month=useName?(ru?(long?ruMonths:ruShort)[m]:long?enMonths[m]:enMonths[m].slice(0,3)):
                    !us||o.month==="2-digit"?pad(m+1):m+1;
                const values={day:o.day==="2-digit"||(!us&&!useName)?pad(day):day,month,
                    year:style==="short"&&us||o.year==="2-digit"?pad(y%100):y};
                let seen=false;
                for(const key of us?["month","day","year"]:["day","month","year"]) {
                    if(!all && !o[key]) continue;
                    if(seen) literal(useName?(key==="year"&&us&&(all||o.day)?", ":" "):ru?".":"/");
                    add(key,values[key]);
                    seen=true;
                }
                if(ru && useName && (all||o.year)) literal(" г.");
            }
            if(time) {
                if(parts.length) literal(", ");
                const hour=d.getUTCHours(),half=o.hour12??us;
                if(o.timeStyle||o.hour) add("hour",half?hour%12||12:pad(hour));
                if(o.timeStyle||o.minute) {
                    if(o.timeStyle||o.hour) literal(":");
                    add("minute",pad(d.getUTCMinutes()));
                }
                if(o.second || o.timeStyle && o.timeStyle!=="short") {
                    if(o.timeStyle||o.minute||o.hour) literal(":");
                    add("second",pad(d.getUTCSeconds()));
                }
                if(half && (o.timeStyle||o.hour)) {literal(" ");add("dayPeriod",hour<12?"AM":"PM");}
            }
            return parts;
        }
    }
    function constructorOf(type) {
        // ECMA-402 also permits calling Intl.NumberFormat() and
        // Intl.DateTimeFormat() directly, without the new operator.
        const make=function(values,options){return new type(values,options);};
        Object.defineProperty(make,"name",{value:type.name});
        make.prototype=type.prototype;
        make.prototype.constructor=make;
        make.supportedLocalesOf=type.supportedLocalesOf;
        return make;
    }
    Object.defineProperty(win,"Intl",{value:{
        NumberFormat:constructorOf(NumberFormat),
        DateTimeFormat:constructorOf(DateTimeFormat),
        getCanonicalLocales:locales
    },writable:true,configurable:true});
    let activeNumbers;
    Number.prototype.toLocaleString=function(values,options) {
        const n=Number.prototype.valueOf.call(this);
        if(values===undefined && options===undefined) {
            if(activeNumbers?._options.locale!==localeOf()) activeNumbers=new NumberFormat();
            return activeNumbers.format(n);
        }
        return new NumberFormat(values,options).format(n);
    };
}
