"use strict";
(Array.isArray(self["webpackChunkOrbitaRoutes"]) ? self["webpackChunkOrbitaRoutes"] : (self["webpackChunkOrbitaRoutes"] = [])).push([[872],{

/***/ 790
(__unused_webpack_module, __webpack_exports__, __webpack_require__) {

__webpack_require__.r(__webpack_exports__);
/* harmony export */ __webpack_require__.d(__webpack_exports__, {
/* harmony export */   activate: () => (/* binding */ activate)
/* harmony export */ });
function activate(button) {
    button.textContent = "Add to plan";
    button.classList.add("active");
    document.getElementById("duration").textContent = "09:30 · 3.2 km";
    document.getElementById("route").textContent = "Cedar ridge";
    document.title = "Cedar ridge";
    history.pushState({route: "ridge"}, "", "/routes/ridge");
    button.addEventListener("click", () => fetch("/pinned"), {once: true});
    fetch("/arrived");
}


/***/ }

}]);
