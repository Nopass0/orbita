import {createApp, h, onMounted, onUpdated, ref} from "/framework.mjs";
import {guide} from "/routes.js";

const site = guide(h, "Vue");
createApp({
    setup() {
        const page = ref(0);
        onMounted(() => site.start(value => {page.value = value;}));
        onMounted(() => site.changed(page.value));
        onUpdated(() => site.changed(page.value));
        return () => site.view(page.value);
    }
}).mount("#mount");
