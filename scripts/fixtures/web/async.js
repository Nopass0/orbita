(() => {
    const get = id => document.getElementById(id);
    let stage = "start", forecast;
    function fail() {
        fetch("/failed");
        throw Error(stage);
    }
    function step(from, to, state = "interactive", script = null) {
        if (stage !== from || document.readyState !== state || document.currentScript !== script)
            fail();
        stage = to;
    }
    function show(values, mode, period, action) {
        const peak = Math.max(...values);
        get("panel").className = mode;
        get("status").textContent = "V8  /  " + document.readyState;
        get("period").textContent = period + "  ·  Скорость ветра";
        get("speed").textContent = "До " + peak + " м/с";
        // Build off-page, as clients do when staging a fragment. The HTTP
        // proof rejects even a single request for these inert resources.
        const draft = document.implementation.createHTMLDocument(period);
        if (draft.defaultView !== null || draft.title !== period) fail();
        const script = draft.createElement("script");
        script.src = "/unexpected-script.js";
        const image = draft.createElement("img");
        image.src = "/unexpected-image.png";
        draft.body.append(script, image);
        const bars = values.map(value => {
            const bar = draft.createElement("i");
            if (value === peak) bar.className = "peak";
            bar.style.height = value * 5 + "px";
            draft.body.appendChild(bar);
            return bar;
        });
        if (bars.some(bar => bar.ownerDocument !== draft)) fail();
        get("chart").replaceChildren(...bars);
        if (bars.some(bar => bar.ownerDocument !== document) ||
            script.ownerDocument !== draft || draft.body.querySelector("i")) fail();
        get("action").textContent = action;
    }

    step("start", "classic", "loading", get("normal"));
    document.addEventListener("readystatechange", () => {
        if (document.readyState === "interactive") step("classic", "interactive");
        else step("script load", "complete", "complete");
    });
    window.deferred = () => step("interactive", "defer", "interactive", get("delay"));
    document.addEventListener("DOMContentLoaded", async () => {
        step("defer", "dom");
        const wind = await (await fetch("/interactive")).json();
        step("dom", "ready");
        show(wind, "live", "Сегодня", "Посмотреть прогноз на завтра");
        fetch("/ready");
    });
    window.forecast = readings => {
        step("click", "async", "interactive", get("late"));
        forecast = readings;
    };
    get("late").onload = () => step("async", "script load");
    get("late").onerror = fail;
    window.addEventListener("load", () => {
        step("complete", "load", "complete");
        show(forecast, "forecast", "Завтра", "Сохранить прогноз");
        fetch("/complete");
    });
    get("action").onclick = event => {
        if (!event.isTrusted) fail();
        if (stage === "ready") {
            step("ready", "click");
            fetch("/unlock");
        } else {
            step("load", "saved", "complete");
            localStorage.setItem("wind", JSON.stringify(forecast));
            if (localStorage.getItem("wind") !== JSON.stringify(forecast)) fail();
            get("panel").className = "forecast saved";
            get("action").textContent = "Прогноз сохранён";
            fetch("/saved");
        }
    };
})();
