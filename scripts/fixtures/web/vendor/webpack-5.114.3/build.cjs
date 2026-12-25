const webpack = require("webpack");
const path = require("node:path");
const fs = require("node:fs");
if (webpack.version !== "5.114.3") throw Error("Rebuild with webpack 5.114.3");
webpack({
    mode: "production",
    context: path.join(__dirname, "source"),
    entry: "./entry.js",
    output: {
        path: path.join(__dirname, "bundle"),
        filename: "entry.js",
        chunkFilename: "[name].js",
        uniqueName: "OrbitaRoutes"
    },
    optimization: {minimize: false},
    devtool: false
}, (error, report) => {
    if (error) throw error;
    if (report.hasErrors()) throw Error(report.toString("errors-only"));
    for (const file of ["entry.js", "ridge.js"]) {
        const target = path.join(__dirname, "bundle", file);
        const source = fs.readFileSync(target, "utf8");
        fs.writeFileSync(target, source.replace(/[ \t]+$/gm, "").trimEnd() + "\n");
    }
});
