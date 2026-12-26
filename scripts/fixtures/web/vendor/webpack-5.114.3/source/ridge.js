export function activate(button) {
    button.textContent = "Add to plan";
    button.classList.add("active");
    document.getElementById("duration").textContent = "09:30 · 3.2 km";
    document.getElementById("route").textContent = "Cedar ridge";
    document.title = "Cedar ridge";
    history.pushState({route: "ridge"}, "", "/routes/ridge");
    button.addEventListener("click", () => fetch("/pinned"), {once: true});
    fetch("/arrived");
}
