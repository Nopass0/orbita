import {html, render} from "./lit-html.js";

class TideCard extends HTMLElement {
  static get observedAttributes() { return ["reading"]; }

  connectedCallback() {
    if (!this.firstChild) {
      const label = document.importNode(document.getElementById("heading").content, true);
      this.append(label);
      this.panel = this.appendChild(document.createElement("section"));
    }
    this.paint();
  }

  attributeChangedCallback() {
    this.paint();
  }

  paint() {
    if (!this.panel || !this.tides) return;
    const high = this.getAttribute("reading") === "high";
    const height = this.tides[high ? 1 : 0];
    const label = high ? "High tide" : "Low tide";
    const next = high ? "low" : "high";
    render(html`
      <div class="gauge" data-water=${high ? "high" : "low"}>
        <p>${label} · ${high ? "16:12" : "10:50"}</p>
        <h1>${(height/100).toFixed(2)} m</h1>
      </div>
      <button type="button" id="water" aria-pressed=${high}
        @click=${() => this.setAttribute("reading", next)}>
        ${high ? "See low tide" : "See high tide"}
      </button>
    `, this.panel);
    document.title = label + " · " + height + " cm";
    fetch("/tide/" + height);
  }
}

const card = document.querySelector("tide-card");
const loaded = customElements.whenDefined("tide-card");
customElements.define("tide-card", TideCard);
loaded.then(async type => {
  if (card instanceof type) {
    const bytes = new Uint8Array(await (await fetch("/tides.bin")).arrayBuffer());
    const marker = new TextDecoder("utf-8", {fatal:true}).decode(bytes.subarray(0,2));
    if (marker !== "OT" || bytes[2] !== 0 || bytes[3] !== 255) return;
    const values = new DataView(bytes.buffer, 4, 4);
    card.tides = [values.getUint16(0, true), values.getUint16(2, true)];
    card.paint();
  }
});
