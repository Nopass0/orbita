const route = document.getElementById("route");
const button = document.getElementById("depart");
const arrival = document.getElementById("pier");
const status = document.getElementById("status");
let ready = false, started = false, moved = false, arrived = false;

new MutationObserver(records => {
    if (records.some(r => r.attributeName === "class" && !r.oldValue))
        started = route.classList.contains("sailing");
}).observe(route, { attributeOldValue: true, attributeFilter: ["class"] });

new ResizeObserver(entries => {
    const width = entries[0].borderBoxSize[0].inlineSize;
    if (width === 220 && !ready) {
        ready = true;
        fetch("/harbor-ready");
    } else if (width === 290 && started && !moved) {
        moved = true;
        button.className = "next";
        button.textContent = "Find arrival pier";
        status.textContent = "On the water · 10 stops";
        fetch("/harbor-changed");
    }
}).observe(route, { box: "border-box" });

new IntersectionObserver(entries => {
    const visible = entries.some(e => e.isIntersecting && e.intersectionRatio >= 0.5);
    if (visible && moved && window.scrollY > 100 && !arrived) {
        arrived = true;
        history.pushState({ stop: 10 }, "", "/pier");
        document.title = "North Pier";
        fetch("/harbor-arrived");
    }
}, { threshold: 0.5 }).observe(arrival);

button.addEventListener("click", () => {
    if (moved) arrival.scrollIntoView({ block: "center", behavior: "smooth" });
    else if (ready) route.className = "sailing";
});
