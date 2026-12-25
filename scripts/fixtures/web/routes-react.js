import {React, client} from "/framework.mjs";
import {guide} from "/routes.js";

const site = guide(React.createElement, "React");
function App() {
    const [page, setPage] = React.useState(0);
    React.useEffect(() => site.start(setPage), []);
    React.useEffect(() => site.changed(page), [page]);
    return site.view(page);
}
const root = client.createRoot(document.getElementById("mount"));
root.render(React.createElement(App));
