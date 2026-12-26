// Servo follows <a download> links as if they were ordinary ones. Hand them to the
// browser instead, which recognises this address and starts a download.
(() => {
  const start = (url, name) => {
    const query = new URLSearchParams({ url, name });
    location.href = "rustrome://download/?" + query;
  };
  addEventListener("click", (event) => {
    if (event.defaultPrevented || event.button !== 0) return;
    const link = event.composedPath().find(
      (node) => node instanceof HTMLAnchorElement && node.hasAttribute("download"));
    if (!link || !link.href) return;
    const url = new URL(link.href);
    // As the standard requires, the attribute only counts for the page's own files.
    const own = url.origin === location.origin;
    if (!own && url.protocol !== "blob:" && url.protocol !== "data:") return;
    event.preventDefault();
    // Servo does not have the `download` property yet.
    const name = link.getAttribute("download");
    if (url.protocol !== "blob:") {
      start(url.href, name);
      return;
    }
    // Only the page itself can read its blobs, so pass on the contents.
    const request = new XMLHttpRequest();
    request.open("GET", url.href);
    request.responseType = "blob";
    request.onload = () => {
      const reader = new FileReader();
      reader.onload = () => start(reader.result, name);
      reader.readAsDataURL(request.response);
    };
    request.send();
  });
})();
