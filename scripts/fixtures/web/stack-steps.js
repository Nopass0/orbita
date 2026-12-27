function twice(reading) {
  const doubled = reading * 2;
  return doubled;
}
function update(value) {
  const metres = twice(value);
  const depth = document.getElementById("depth");
  depth.className = metres === 6 ? "ready" : "";
  document.getElementById("level").textContent = metres + " m";
  fetch("/reading/" + metres);
}
update(3);
