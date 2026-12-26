const tide = [1, 2, 3];
let metres = 0;
for (const delta of tide) {
  metres += delta;
}

const view = document;
const level = view.getElementById("level");
level.textContent = metres + " m";
view.getElementById("depth").className = "ready";
console.info("Level", metres);
fetch("/reading/" + metres);
