// What became of a page that has loaded: its type, how it failed, and why. Servo's own error
// pages count as loaded, so they are recognised by what is in them.
(() => {
  const message = document.body?.firstElementChild?.textContent ?? "";
  const has = (id) => document.getElementById(id) !== null;
  if (document.title === "Certificate error" && has("allow") && has("leave") && has("bytes")) {
    return [document.contentType, "certificate", message];
  }
  const start = "Could not load the requested page: ";
  if (document.title === "Error loading page" && message.startsWith(start)) {
    return [document.contentType, "network", message.slice(start.length)];
  }
  return [document.contentType, "", ""];
})()
