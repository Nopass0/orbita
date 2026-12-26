const image = document.querySelector("picture img");
const label = document.getElementById("label");
const button = document.getElementById("plan");
const compact = matchMedia("(max-width: 680px)").matches;
const expected = compact ? "/cove.svg" : "/ridge.svg";
await image.decode();
if (!image.complete || !image.currentSrc.endsWith(expected) ||
    image.naturalWidth !== (compact ? 360 : 640) || image.naturalHeight !== 192)
    throw Error("Wrong trail image");
document.getElementById("title").textContent = compact ? "Sunset Cove" : "Juniper Ridge";
label.textContent = compact ? "Coastal path · 2.1 km" : "Mountain path · 4.8 km";
button.addEventListener("click", async () => {
    button.className = "done";
    button.textContent = "Trail saved";
    history.pushState({ saved: true }, "", "/trail");
    await fetch("/saved");
});
await fetch("/ready" + expected);
