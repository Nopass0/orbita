// Two renderers share the same site data, layout and browser navigation.
export function guide(h, name) {
    const walks = [
        {
            title: "A day at the coast",
            notes: "Saturday, 07 September",
            steps: [
                ["Morning", "Cliff walk", "3.8 km  ·  65 min"],
                ["Afternoon", "Harbour market", "1.2 km  ·  25 min"]
            ]
        },
        {
            title: "Cliff walk",
            notes: "Start from the lighthouse at 09:30",
            steps: [
                ["First stop", "Granite steps", "Walk north for 1.6 km."],
                ["Second stop", "West beach", "Follow the blue trail."]
            ]
        }
    ];
    let sequence = 0;
    let update;
    function changed(page) {
        const data = walks[page];
        document.title = data.title + " · " + name;
        const step = ++sequence;
        requestAnimationFrame(() => {
            if (document.querySelector("h2")?.textContent !== data.title) return;
            if (history.state?.page !== page) return;
            const parameters = new URLSearchParams();
            parameters.set("step", step);
            parameters.set("path", location.pathname);
            fetch("/event?" + parameters);
        });
    }
    function visit(page) {
        history.pushState({page}, "", "/walk");
        update(page);
    }
    return {
        start(setPage) {
            update = setPage;
            history.replaceState({page:0}, "", "/guide");
            window.addEventListener("popstate", event => {
                const page = event.state.page;
                update(page);
            });
        },
        changed,
        view(page) {
            const {title, notes, steps} = walks[page];
            return h("div", null, [
                h("h2", null, title),
                h("p", null, notes),
                h("div", {class:"grid"}, steps.map(([time, place, text]) =>
                    h("article", {key:time}, [
                        h("small", null, time),
                        h("h4", null, place),
                        h("span", null, text)
                    ])
                )),
                h("button", {
                    type:"button", class:page ? "secondary" : "",
                    onClick:() => page ? history.back() : visit(1)
                }, page ? "Back to itinerary" : "Open morning walk")
            ]);
        }
    };
}
