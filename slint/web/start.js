import init from "./squiggle.js";

// Slint starts its event loop by throwing this, so that it never returns. It is not a fault.
const loop = "Using exceptions for control flow";

init().catch((error) => {
  if (!String(error).includes(loop)) {
    document.documentElement.setAttribute("data-failed", String(error));
    throw error;
  }
});
