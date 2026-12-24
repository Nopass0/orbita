import {html, render} from "lit";
import {walks} from "routes/walks.mjs";

const root = document.getElementById("board");
const resolve = import.meta.resolve;
if (resolve("lit") !== location.origin + "/vendor/lit-html.js" ||
    import.meta.url !== document.baseURI + "trails.mjs" ||
    location.pathname !== "/trails") throw Error("Module context");

function show(index) {
  const trip = walks[index], other = 1-index;
  const metric = (title, value) => html`<div><span>${title}</span><b>${value}</b></div>`;
  render(html`<article class=${trip.key}>
    <div class="hero" aria-hidden="true"></div>
    <section>
      <small>WALK 0${index+1} / 02</small>
      <h1>${trip.name}</h1>
      <p>${trip.note}</p>
      <footer>
        ${metric("Distance", trip.distance)}
        ${metric("Walk time", trip.duration)}
        ${metric("Terrain", trip.terrain)}
      </footer>
      <button id="switch" @click=${() => show(other)}>Explore ${walks[other].name}</button>
    </section>
  </article>`, root);
  document.title = trip.name + " | Northline Outdoors";
  fetch("visit/" + trip.key);
}
show(0);
