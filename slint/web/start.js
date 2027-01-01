import init from "./squiggle.js";
import { open } from "./disk.js";
import "./io.js";

// Slint starts its event loop by throwing this, so that it never returns. It is not a fault.
const loop = "Using exceptions for control flow";
const root = document.documentElement;
const note = document.getElementById("note");

// Two tabs would save over each other, so only one has the notes. A new one asks for them.
const tabs = new BroadcastChannel("squiggle");
const wait = (ms) => new Promise((go) => setTimeout(go, ms));

async function alone() {
  let other = false;
  const hear = ({ data }) => { other ||= data === "here"; };
  tabs.addEventListener("message", hear);
  tabs.postMessage("anyone?");
  await wait(150);
  tabs.removeEventListener("message", hear);
  return !other;
}

function ask(text, button) {
  note.hidden = false;
  note.querySelector("p").textContent = text;
  const own = note.querySelector("button");
  own.textContent = button;
  return new Promise((go) => { own.onclick = go; });
}

async function start() {
  if (!(await alone())) {
    await ask("Squiggle is open in another tab.", "Use it here");
    tabs.postMessage("give");
    for (let i = 0; i < 20 && !(await alone()); i++);
    note.hidden = true;
  }
  await open();
  tabs.addEventListener("message", ({ data }) => {
    if (data === "anyone?") tabs.postMessage("here");
    // Leaving the page saves what was typed.
    if (data === "give") location.replace("about:blank");
  });
  await init();
}

start().catch((error) => {
  if (!String(error).includes(loop)) {
    root.setAttribute("data-failed", String(error));
    ask("Squiggle could not start in this browser.", "Try again").then(() => location.reload());
    throw error;
  }
});
