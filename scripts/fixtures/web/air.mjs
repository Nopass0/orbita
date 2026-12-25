import { LitElement, css, html } from "lit-element";

class AirReport extends LitElement {
  static properties = {
    station: { type: String },
    evening: { type: Boolean },
    metric: { type: Boolean }
  };
  static styles = css`
    :host { display:block; --ink:#153c59; }
    article { background:#fff; border-radius:26px; padding:12px; box-shadow:0 8px 24px #27588218; }
    section { border-radius:19px; padding:22px; color:#fff; position:relative; }
    .day section { background:linear-gradient(130deg,#1c6ca0,#298d99); }
    .dusk section { background:linear-gradient(130deg,#313d76,#855478); }
    .sky { position:absolute; width:57px; height:57px; top:27px; right:23px;
           border-radius:30px; background:#ffdf9c; box-shadow:0 3px 18px #ffebbe55;
           transition:transform .23s ease-in-out,background-color .23s ease-in-out; }
    .dusk .sky { transform:translateY(12px); background:#d9e3ff; }
    .station { display:block; font-size:14px; margin-bottom:4px; }
    slot[name=place]::slotted(strong){color:#fff;line-height:1.2;}
    h1 {font-size:56px; line-height:1; margin:18px 0 8px;}
    p { margin:0; font-size:17px; }
    footer { display:flex; align-items:center; justify-content:space-between;
             padding:20px 8px; color:var(--ink); }
    ::slotted(span) { font-size:14px; color:#426788; }
    #unit { width:26px; height:26px; }
    .search { display:flex; gap:9px; align-items:center; margin:0 4px 12px; }
    .search label { background:#d6d4f5; }
    #city { flex:1; min-width:0; padding:6px 10px; height:40px; font-size:15px;
            color:var(--ink); background:#f1f5fa; border:1px solid #b3cfde; border-radius:14px; }
    label { display:block; width:114px; text-align:center; background:#b7dada; border-radius:16px; font-size:14px; padding:7px 11px; }
    .units { display:flex; gap:7px; align-items:center; }
    button { display:block; width:100%; height:48px; color:white; font-size:16px;
             font-weight:bold; border:0; border-radius:18px; transition:background-color .2s ease; }
    .day button {background-color:#156394;}
    .dusk button {background-color:#554188;}
    @media (max-width:510px) {section {padding:24px 18px;} footer {padding:22px 4px;}}
  `;

  constructor() {
    super();
    this.evening = false;
    this.metric = true;
  }
  render() {
    const c = this.evening ? 12 : 18;
    const degrees = this.metric ? c+"°C" : Math.round(c*1.8+32)+"°F";
    return html`
      <article class=${this.evening?"dusk":"day"}>
        <section>
          <div class="sky"></div>
          <span class="station">${this.station}</span>
          <slot name="place">Forecast location</slot>
          <h1>${degrees}</h1>
          <p>${this.evening?"Evening · Passing clouds":"Afternoon · Mostly sunny"}</p>
        </section>
        <footer>
          <slot name="foot"></slot>
          <div class="units">
            <input type="checkbox" id="unit" @change=${this.units}>
            <label for="unit">Fahrenheit</label>
          </div>
        </footer>
        <div class="search">
          <label for="city">Find station</label>
          <input id="city" type="text" placeholder="Name or code" @input=${this.search}>
        </div>
        <button id="forecast" @click=${this.next}>${this.evening?"Show afternoon":"Show evening"}</button>
      </article>
    `;
  }
  next() { this.evening = !this.evening; }
  units(e) { this.metric = !e.target.checked; }
  search(e) {
    if(e.target.value !== "sea") return;
    if(document.activeElement !== this || this.shadowRoot.activeElement !== e.target)
      throw Error("Incorrect keyboard focus");
    document.title = this.station + " / sea";
    fetch("/observed/sea");
  }
  updated() {
    const slot = this.shadowRoot.querySelector('slot[name="place"]');
    if (slot.assignedElements()[0] !== this.firstElementChild || document.querySelector("#forecast")) {
      throw Error("Component boundary");
    }
    const stage = (this.evening ? "dusk" : "day") + (this.metric ? "-c" : "-f");
    document.title = this.station + " / " + stage;
    fetch("/observed/" + stage);
  }
}

const host = document.querySelector("air-report");
document.addEventListener("click", e => {
  if(e.composedPath()[0]?.id === "forecast") {
    if(!e.composed || e.target !== host) throw Error("Click escaped the component");
    fetch("/observed/click");
  }
});
customElements.define("air-report", AirReport);
