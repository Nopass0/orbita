// Plyr provides the controls, click handlers, labels and elapsed time.
const clip = document.getElementById("screenvideo");
const statusLine = document.getElementById("status");
const player = new Plyr(clip, {
    controls: ["play", "current-time", "duration", "mute"],
    loadSprite: false, iconUrl: "", muted: true, volume: 0.75,
    fullscreen: {enabled: false}, storage: {enabled: false}
});
document.querySelector('[data-plyr="play"]').id = "toggle";
document.querySelector('[data-plyr="mute"]').id = "sound";
let ready = false, loaded = false, started = false, announced = false;
function show() {
    if (announced || (window.segments && window.segments.readyState !== "ended")) return;
    if (ready && loaded && player.duration === 2 &&
        clip.videoWidth === 96 && clip.videoHeight === 64 &&
        clip.buffered.length === 1 && clip.buffered.end(0) === 2) {
        announced = true;
        statusLine.textContent = "96 × 64 · Ready";
        fetch("/studio-ready");
    }
}
clip.addEventListener("buffercomplete", show);
player.on("ready", () => { ready = true; show(); });
player.on("loadedmetadata", () => { loaded = true; show(); });
player.on("volumechange", () => {
    if (!player.muted && player.volume === 0.75) {
        statusLine.textContent = "Sound on · 75%";
        fetch("/studio-sound");
    }
});
document.getElementById("mid").onclick = () => {
    player.currentTime = player.duration / 2;
};
player.on("seeked", () => {
    if (player.currentTime === 1 && player.paused) {
        statusLine.textContent = "Halfway · 00:01";
        fetch("/studio-seek");
    }
});
player.on("playing", () => {
    if (!started && !player.muted) {
        started = true;
        statusLine.textContent = "Now playing";
        fetch("/studio-playing");
    }
});
player.on("ended", () => {
    if (!started || player.currentTime !== 2) return;
    statusLine.textContent = "Film complete";
    statusLine.classList.add("finished");
    document.title = "Film complete";
    history.pushState({film: 3}, "", "/studio/3");
    fetch("/studio-ended");
});
