function station(name, readings) {
  let metres = 0;
  for (const reading of readings) {
    metres += reading;
  }
  const ready = metres > 0;
  debugger;
  const depth = document.getElementById("depth");
  depth.className = ready ? "ready" : "";
  document.getElementById("level").textContent = metres + " m";
  fetch("/reading/" + metres);
}
function refresh() {
  station("North harbour", [1, 2, 3]);
}
refresh();
