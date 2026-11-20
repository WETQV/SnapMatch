import "@fontsource/onest/400.css";
import "@fontsource/onest/500.css";
import "@fontsource/onest/600.css";
import "@fontsource/ibm-plex-mono/400.css";
import "./app.css";
import { mount } from "svelte";
import App from "./App.svelte";
import { load } from "./lib/appearance.svelte";

void load();

const target = document.getElementById("app");
if (!target) throw new Error("нет #app в index.html");
export default mount(App, { target });
