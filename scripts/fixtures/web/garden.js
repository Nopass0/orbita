import { Component, h, render } from "./preact.mjs";

class Sampling extends Component {
    state = { pending: false, value: null };

    measure = async event => {
        event.preventDefault();
        this.setState({ pending: true });
        const sample = await (await fetch("measure?mean=" + this.props.mean)).json();
        const value = document.querySelector("#sample");
        value.value = sample.value;
        document.querySelector("#note").innerHTML =
            "<strong>Moisture</strong> " + sample.value + "%";
        this.setState({ value: sample.value }, () => fetch("ready?value=" + value.value));
    };

    render(_, state) {
        if (state.value !== null) {
            return h("button", { id: "save", key: "save", type: "submit" }, "Save reading");
        }
        return h("button", {
            id: "measure", key: "measure", type: "button",
            onClick: this.measure, disabled: state.pending,
        }, state.pending ? "Measuring…" : "Take a reading");
    }
}

document.addEventListener("DOMContentLoaded", async () => {
    const title = document.getElementById("reading");
    const values = await (await fetch("readings")).json();
    const mean = values.map(v => v * 10).reduce((total, v) => total + v, 0) / values.length / 10;
    title.textContent = mean.toFixed(1) + " C";
    title.classList.add("fresh");
    document.title = "Field Notes | " + title.textContent;
    render(h(Sampling, { mean }), document.querySelector("form > #controls"));
    requestAnimationFrame(() => fetch("ready?mean=" + mean));
});
