import init from "./dash-ui.js";
// A page left behind by a failed download must say so: a blank one looks like a fault in the server.
init().catch(e => {
  const p = document.getElementById("boot");
  if (p) p.textContent = "The page could not start (" + e + "). Reload it, or use the old page at /classic.";
});
