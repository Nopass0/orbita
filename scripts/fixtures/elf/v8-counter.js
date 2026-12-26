// Fixed offline document. Vue's renderer owns all visible nodes and handles
// a normal click delivered by the same dispatch function as a system tab.
(() => {
    "use strict";
    const tab = document.URL === "http://10.0.2.2:18167/v8" ||
                document.URL === "http://10.0.2.2:18167/article";
    if (Vue.version !== "3.5.13" || typeof process !== "undefined" ||
        typeof require !== "undefined" || (!tab && document.URL !== "about:blank")) {
        throw Error("unexpected offline environment");
    }
    const { h, ref, createApp, nextTick } = Vue;
    function confirm() {
        const value = document.getElementById("value").textContent;
        if (value !== "41" && value !== "42") throw Error("unexpected counter");
        if (value === "42") document.getElementById("add").style.backgroundColor = "#087d64";
        fetch("/v8/" + value);
    }
    const style = document.createElement("style");
    style.textContent = `
        body { margin:0; background:#eff3fa; color:#16223d; font:16px sans-serif; }
        main { max-width:390px; margin:42px auto; padding:30px; background:white;
               border:1px solid #e1e8f5; border-radius:26px; }
        header { display:flex; justify-content:space-between; align-items:center;
                 font-size:15px; font-weight:bold; color:#40506b; }
        header span { color:#03795d; background:#def7ee; font-size:14px;
                      padding:6px 12px; border-radius:20px; }
        h1 { margin:36px 0 0; font-size:28px; }
        output { display:block; font-size:80px; font-weight:bold; line-height:104px; }
        p { color:#506385; margin:0 0 16px; }
        .track { height:8px; border-radius:4px; background:#e9eef7; }
        .bar { height:8px; border-radius:4px; background:#3461eb; }
        button { margin-top:30px; width:100%; color:white; background:#244fd4;
                 padding:16px; border:0; border-radius:14px; font-weight:bold; font-size:17px; }
    `;
    document.head.appendChild(style);
    createApp({
        setup() {
            const total = ref(41);
            function add(event) {
                event.preventDefault();
                total.value++;
                if (tab) nextTick(confirm);
            }
            return () => h("main", [
                h("header", ["Orbita  /  V8", h("span", "Vue " + Vue.version)]),
                h("h1", "Счётчик"),
                h("output", {id:"value"}, String(total.value)),
                h("p", "Цель на день — 50"),
                h("div", {class:"track"}, [
                    h("div", {class:"bar", style:{width:2 * total.value + "%"}})
                ]),
                h("button", {type:"button", id:"add", onClick:add}, "Прибавить 1")
            ]);
        }
    }).mount("#app");
    if (tab) nextTick(confirm);
    else __orbita.dispatch([2]);
})();
