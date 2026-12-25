// This bundle deliberately leaves Webpack's public path on "auto".
// That exercises currentScript on the initial script and the chunk.
const open = document.getElementById("show");
const base = document.currentScript;
if (!(base instanceof HTMLScriptElement)) throw new Error("script instance");
if (!base.src.endsWith("/assets/entry.js")) throw new Error("script URL");
window.showRoute = () => import(/* webpackChunkName: "ridge" */ "./ridge.js");
open.addEventListener("click", async () => {
    try {
        const route = await window.showRoute();
        if (route !== await window.showRoute()) throw new Error("module cache");
        route.activate(open);
    } catch (error) {
        open.textContent = "Unavailable";
        fetch("/failed");
    }
}, {once:true});
Promise.resolve().then(() => {
    if (document.currentScript === null) fetch("/online");
});
